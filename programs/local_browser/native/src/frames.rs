use crate::{packet, Rect, Result};
use image::{
    imageops::{resize, FilterType},
    RgbImage,
};
use std::io::Write;

pub fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|x| x.to_le_bytes()).collect()
}

// Estimate a vertical shift cheaply, then compare every tile to correct any mismatch.
fn scroll(old: &RgbImage, new: &RgbImage) -> i32 {
    let (w, h) = new.dimensions();
    let rows = |im: &RgbImage| {
        (0..h)
            .map(|y| {
                (0..w).step_by(13).fold(0u64, |hash, x| {
                    let [r, g, b] = im.get_pixel(x, y).0;
                    hash.rotate_left(7) ^ u32::from_be_bytes([0, r, g, b]) as u64
                })
            })
            .collect::<Vec<_>>()
    };
    let a = rows(old);
    let b = rows(new);
    let score = |dy: i32| {
        (0..h as i32)
            .step_by(3)
            .filter(|&y| a.get((y - dy) as usize) == Some(&b[y as usize]))
            .count()
    };
    let mut best = score(0) + h as usize / 24;
    let mut shift = 0;
    if best < h as usize / 3 {
        let max = (h as i32 / 2).min(360);
        for d in -max..=max {
            let n = score(d);
            if n > best {
                best = n;
                shift = d;
            }
        }
    }
    shift
}

pub fn desktop(
    out: &mut impl Write,
    prev: &mut Option<RgbImage>,
    img: RgbImage,
    skip: Option<Rect>,
) -> Result<bool> {
    let (w, h) = img.dimensions();
    let old = prev.as_ref().filter(|o| o.dimensions() == (w, h));
    let dy = if skip.is_none() {
        old.map_or(0, |o| scroll(o, &img))
    } else {
        0
    };
    let mut dirty = dy != 0;
    if dirty {
        packet(out, 10, &words(&[dy as u16, 0]))?;
    }
    for y in (0..h).step_by(64) {
        for x in (0..w).step_by(64) {
            let tw = (w - x).min(64);
            let th = (h - y).min(64);
            if let Some([l, t, r, b]) = skip {
                if old.is_some()
                    && x >= l.into()
                    && y >= t.into()
                    && x + tw <= u32::from(l) + u32::from(r)
                    && y + th <= u32::from(t) + u32::from(b)
                {
                    continue;
                }
            }
            let row = |yy: u32| ((yy * w + x) * 3) as usize..((yy * w + x + tw) * 3) as usize;
            if let Some(o) = old {
                let sy = y as i32 - dy;
                if sy >= 0
                    && sy + th as i32 <= h as i32
                    && (0..th).all(|i| img.as_raw()[row(y + i)] == o.as_raw()[row(sy as u32 + i)])
                {
                    continue;
                }
            }
            let mut payload = words(&[x as u16, y as u16, tw as u16, th as u16]);
            let [r, g, b] = img.get_pixel(x, y).0;
            if (0..th).all(|i| {
                img.as_raw()[row(y + i)]
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .all(|p| *p == [r, g, b])
            }) {
                payload.extend([b, g, r, 0]);
                packet(out, 12, &payload)?;
            } else {
                payload.reserve((tw * th * 3) as usize);
                for i in 0..th {
                    for p in img.as_raw()[row(y + i)].as_chunks::<3>().0 {
                        payload.extend([p[2], p[1], p[0]]);
                    }
                }
                packet(out, 11, &payload)?;
            }
            dirty = true;
        }
    }
    if dirty {
        packet(out, 13, &[])?;
    }
    *prev = Some(img);
    Ok(dirty)
}

pub fn size([_, _, w, h]: Rect, (mw, mh): (u16, u16)) -> [u16; 2] {
    let scale = 1f64.min(mw as f64 / w as f64).min(mh as f64 / h as f64);
    [w, h].map(|v| ((v as f64 * scale) as u16 & !1).max(2))
}

// BT.601 limited range, averaging chroma over each 2x2 block.
pub fn i420(img: RgbImage, [w, h]: [u16; 2]) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let rgb = if img.dimensions() == (w as u32, h as u32) {
        img
    } else {
        resize(&img, w as u32, h as u32, FilterType::Triangle)
    };
    let mut yuv = vec![0; w * h * 3 / 2];
    let data = rgb.as_raw();
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let i = y * w + x;
            let (mut u, mut v) = (0, 0);
            for j in [i, i + 1, i + w, i + w + 1] {
                let (r, g, b) = (
                    data[3 * j] as i32,
                    data[3 * j + 1] as i32,
                    data[3 * j + 2] as i32,
                );
                yuv[j] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
                u += -38 * r - 74 * g + 112 * b;
                v += 112 * r - 94 * g - 18 * b;
            }
            let k = w * h + y / 2 * (w / 2) + x / 2;
            yuv[k] = (((u + 512) >> 10) + 128) as u8;
            yuv[k + w * h / 4] = (((v + 512) >> 10) + 128) as u8;
        }
    }
    yuv
}
