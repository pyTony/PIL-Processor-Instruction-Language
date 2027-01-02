//! Bounded decoded-instruction/PIL cache. Guest execution still interprets tokens.
use std::collections::{HashMap, VecDeque};
use std::hash::BuildHasherDefault;
use std::rc::Rc;
use super::address::CodeContext;
use super::guest::{Decoded, FetchWindow, GuestError, Image};
use super::memory::Ram;

/// Decoded instructions kept across linear addresses before incremental eviction.
pub const CAPACITY: usize = 131_072;
const FAST_SLOTS: usize = 32_768;
const VARIANTS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats { pub hits: u64, pub misses: u64, pub invalidations: u64, pub evictions: u64 }

/// Multiplicative hash for linear addresses (host-only cache index).
#[derive(Default, Clone, Copy)]
struct LinearHash(u64);
impl std::hash::Hasher for LinearHash {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(8) ^ u64::from(b)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.0 = (u64::from(n) ^ self.0).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

#[derive(Clone, Debug)]
struct Entry {
    eip: u32,
    context: CodeContext,
    window: FetchWindow,
    signature: [u8; 15],
    decoded: Rc<Decoded>,
    code_stamp: Option<super::memory::CodeStamp>,
}

impl Entry {
    #[inline]
    fn matches(&self, eip: u32, context: CodeContext, window: FetchWindow) -> bool {
        self.eip == eip && self.context == context && self.window == window
    }

    #[inline]
    fn unchanged(&mut self, linear: Option<u32>, ram: &Ram) -> bool {
        let Some(at) = linear else { return false; };
        let Some(stamp) = &mut self.code_stamp else { return false; };
        ram.code_unchanged_sync(stamp, at, self.decoded.length as usize)
    }
}

#[inline]
fn fast_slot(linear: u32) -> usize {
    (((linear.wrapping_mul(0x9e37_79b9)) >> 17) as usize) & (FAST_SLOTS - 1)
}

#[inline]
fn replaces_in_bucket(entry: &Entry, eip: u32, context: CodeContext) -> bool {
    if entry.eip != eip { return false; }
    if entry.context.real_mode && context.real_mode { return true; }
    !entry.context.real_mode && !context.real_mode && entry.context == context
}

#[derive(Clone, Debug)]
pub struct DecodeCache {
    enabled: bool,
    capacity: usize,
    entries: HashMap<u32, Vec<Entry>, BuildHasherDefault<LinearHash>>,
    order: VecDeque<u32>,
    fast: Box<[Option<(u32, Entry)>]>,
    stats: Stats,
}

impl Default for DecodeCache {
    fn default() -> Self {
        Self {
            enabled: true,
            capacity: CAPACITY,
            entries: HashMap::default(),
            order: VecDeque::new(),
            fast: vec![None; FAST_SLOTS].into_boxed_slice(),
            stats: Stats::default(),
        }
    }
}

impl DecodeCache {
    /// A smaller cache, so tests can fill one with a small image.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_capacity(capacity: usize) -> Self {
        Self { capacity: capacity.clamp(1, CAPACITY), ..Self::default() }
    }
    pub fn enabled(&self) -> bool { self.enabled }
    pub fn stats(&self) -> Stats { self.stats }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.fast.fill(None);
        self.stats = Stats::default();
    }
    pub fn set_enabled(&mut self, enabled: bool) { self.enabled = enabled; self.clear(); }
    pub fn summary(&self) -> String {
        format!(
            "cache={} entries={}/{} hits={} misses={} invalidations={} evictions={}",
            if self.enabled { "on" } else { "off" },
            self.entries.len(),
            self.capacity,
            self.stats.hits,
            self.stats.misses,
            self.stats.invalidations,
            self.stats.evictions
        )
    }

    fn evict_incrementally(&mut self) {
        let target = (self.capacity / 4).max(1);
        let mut evicted = 0usize;
        while evicted < target {
            let Some(old_key) = self.order.pop_front() else { break; };
            if self.entries.remove(&old_key).is_some() {
                let slot = fast_slot(old_key);
                if self.fast[slot].as_ref().is_some_and(|(k, _)| *k == old_key) {
                    self.fast[slot] = None;
                }
                self.stats.evictions += 1;
                evicted += 1;
            }
        }
        if self.entries.len() >= self.capacity {
            self.stats.evictions += self.entries.len() as u64;
            self.entries.clear();
            self.order.clear();
            self.fast.fill(None);
        }
    }

    pub fn fetch(&mut self, image: &Image, ram: &Ram, eip: u32) -> Result<Rc<Decoded>, GuestError> {
        if !self.enabled { return image.decode(ram, eip).map(Rc::new); }
        self.fetch_with_signature(image, ram, eip).map(|(decoded, _)| decoded)
    }

    /// Return the bytes validated by this lookup so block planning need not
    /// translate and read the instruction again.
    pub(crate) fn fetch_with_signature(&mut self, image: &Image, ram: &Ram, eip: u32) -> Result<(Rc<Decoded>, [u8; 15]), GuestError> {
        if !self.enabled {
            let decoded = Rc::new(image.decode(ram, eip)?);
            let bytes = image.fetch_signature(ram, eip, decoded.length)?;
            return Ok((decoded, bytes));
        }
        let checked_linear = image.segments[1].base.checked_add(eip);
        let linear = image.segments[1].base.wrapping_add(eip);
        let context = image.code_context();
        let window = image.fetch_window();
        let slot = fast_slot(linear);
        if let Some((cached_linear, entry)) = &mut self.fast[slot] {
            if *cached_linear == linear && entry.matches(eip, context, window) {
                if entry.unchanged(checked_linear, ram) {
                    self.stats.hits += 1;
                    return Ok((Rc::clone(&entry.decoded), entry.signature));
                }
                if let Ok(signature) = image.fetch_signature(ram, eip, entry.decoded.length) {
                    if signature == entry.signature {
                        // A write reached the instruction's line but left
                        // its bytes: trust them again from here.
                        let decoded = Rc::clone(&entry.decoded);
                        let length = entry.decoded.length as usize;
                        let stamp = checked_linear.and_then(|at| ram.watch_code(at, length));
                        entry.code_stamp = stamp;
                        if let Some(bucket) = self.entries.get_mut(&linear) {
                            if let Some(e) = bucket.iter_mut().find(|e| e.matches(eip, context, window)) {
                                e.code_stamp = stamp;
                            }
                        }
                        self.stats.hits += 1;
                        return Ok((decoded, signature));
                    }
                }
            }
        }
        if let Some(bucket) = self.entries.get_mut(&linear) {
            let mut cur_bus = None;
            let mut is_other_phys = |e: &Entry| {
                e.code_stamp.is_some_and(|s| s.other_physical(*cur_bus.get_or_insert_with(|| ram.bus_address(linear, false).ok())))
            };
            for idx in 0..bucket.len() {
                if bucket[idx].matches(eip, context, window) {
                    if bucket[idx].unchanged(checked_linear, ram) {
                        let e = &bucket[idx];
                        self.fast[slot] = Some((linear, e.clone()));
                        self.stats.hits += 1;
                        return Ok((Rc::clone(&e.decoded), e.signature));
                    }
                    if is_other_phys(&bucket[idx]) {
                        // Different CR3 physical frame at the same linear address:
                        // keep this variant intact for when the guest switches back.
                        continue;
                    }
                    // A write reached the instruction's line: compare its bytes,
                    // and trust them again from here if they are the same.
                    match image.fetch_signature(ram, eip, bucket[idx].decoded.length) {
                        Ok(signature) if signature == bucket[idx].signature => {
                            let length = bucket[idx].decoded.length as usize;
                            let stamp = checked_linear.and_then(|at| ram.watch_code(at, length));
                            bucket[idx].code_stamp = stamp;
                            let e = &bucket[idx];
                            self.fast[slot] = Some((linear, e.clone()));
                            self.stats.hits += 1;
                            return Ok((Rc::clone(&e.decoded), e.signature));
                        }
                        Err(error) => {
                            if self.fast[slot].as_ref().is_some_and(|(k, e)| *k == linear && replaces_in_bucket(e, eip, context)) {
                                self.fast[slot] = None;
                            }
                            bucket.remove(idx);
                            if bucket.is_empty() { self.entries.remove(&linear); }
                            self.stats.invalidations += 1;
                            return Err(error);
                        }
                        _ => {}
                    }
                }
            }
            if let Some(idx) = bucket.iter().position(|e| replaces_in_bucket(e, eip, context) && !is_other_phys(e)) {
                if self.fast[slot].as_ref().is_some_and(|(k, e)| *k == linear && replaces_in_bucket(e, eip, context)) {
                    self.fast[slot] = None;
                }
                bucket.remove(idx);
                if bucket.is_empty() { self.entries.remove(&linear); }
                self.stats.invalidations += 1;
            }
        }
        self.stats.misses += 1;
        let decoded = Rc::new(image.decode(ram, eip)?);
        let signature = image.fetch_signature(ram, eip, decoded.length)?;
        let is_new_key = !self.entries.contains_key(&linear);
        if is_new_key && self.entries.len() >= self.capacity {
            self.evict_incrementally();
        }
        if is_new_key && self.order.len() >= self.capacity.saturating_mul(2) {
            self.order.retain(|k| self.entries.contains_key(k));
        }
        let code_stamp = checked_linear.and_then(|at| ram.watch_code(at, decoded.length as usize));
        let entry = Entry {
            eip,
            context,
            window,
            signature,
            decoded: Rc::clone(&decoded),
            code_stamp,
        };
        self.fast[slot] = Some((linear, entry.clone()));
        let bucket = self.entries.entry(linear).or_insert_with(|| {
            self.order.push_back(linear);
            // Most addresses only ever use one code context.
            Vec::with_capacity(1)
        });
        if bucket.len() >= VARIANTS { bucket.pop(); }
        bucket.insert(0, entry);
        Ok((decoded, signature))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/cache.rs"]
mod tests;
