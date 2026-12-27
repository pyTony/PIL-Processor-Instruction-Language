//! Pure-Rust user-mode virtual Ethernet NAT stack (10.0.2.0/24).
//!
//! Translates guest Ethernet frames (ARP, DHCP, ICMP echo, UDP/DNS, TCP) into
//! host `std::net` sockets without requiring administrator privileges or host
//! TAP/Npcap drivers. All host I/O is non-blocking so the guest CPU never stalls.
use std::collections::{HashMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream, UdpSocket};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const GUEST_MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
pub const GATEWAY_MAC: [u8; 6] = [0x52, 0x55, 0x0a, 0x00, 0x02, 0x02];
pub const GUEST_IP: [u8; 4] = [10, 0, 2, 15];
pub const GATEWAY_IP: [u8; 4] = [10, 0, 2, 2];
pub const DNS_IP: [u8; 4] = [10, 0, 2, 3];
pub const SUBNET_MASK: [u8; 4] = [255, 255, 255, 0];

const UPSTREAM_DNS: [u8; 4] = [1, 1, 1, 1];
const MAX_UDP_FLOWS: usize = 32;
const MAX_TCP_FLOWS: usize = 64;
const MAX_ICMP_IN_FLIGHT: usize = 16;
const TCP_MSS: usize = 1460;
const TCP_WINDOW: u16 = 32768;

struct IcmpPending {
    src_ip: [u8; 4],
    dst_ip: [u8; 4],
    reply_body: Vec<u8>,
    rx: mpsc::Receiver<bool>,
}

type FlowKey = ([u8; 4], u16, [u8; 4], u16);

struct UdpFlow {
    socket: UdpSocket,
    last_used: Instant,
}

enum TcpState {
    Connecting(mpsc::Receiver<std::io::Result<TcpStream>>),
    Established(TcpStream),
    Closing,
}

struct TcpFlow {
    state: TcpState,
    /// Next sequence number we expect from the guest (our ACK number).
    guest_next_seq: u32,
    /// Next sequence number we will send to the guest.
    our_seq: u32,
    /// Last ACK received from the guest.
    guest_ack: u32,
    /// Guest's advertised receive window.
    guest_wnd: u16,
    /// Pending bytes to write to host TcpStream if WouldBlock.
    tx_buf: VecDeque<u8>,
    /// Unacknowledged host -> guest bytes starting at `sent_base` for fast retransmit / RTO.
    sent_base: u32,
    sent_buf: VecDeque<u8>,
    dup_acks: u8,
    /// True after guest has sent FIN (half-close); host -> guest data may still flow.
    guest_fin: bool,
    /// True after we have sent FIN to the guest (host EOF).
    our_fin: bool,
    last_ack_or_tx: Instant,
    last_used: Instant,
}

pub struct NatStack {
    guest_mac: [u8; 6],
    rx_queue: VecDeque<Vec<u8>>,
    ip_id: u16,
    isn_seed: u32,
    udp_flows: HashMap<FlowKey, UdpFlow>,
    tcp_flows: HashMap<FlowKey, TcpFlow>,
    icmp_pending: Vec<IcmpPending>,
    last_poll: Instant,
    poll_skip: u8,
    /// Allow external host sockets (`true` in `--net`, `false` in offline unit tests).
    allow_host_io: bool,
}

impl Clone for NatStack {
    /// Cloned machines start with an empty host socket table (like DecodeCache).
    fn clone(&self) -> Self {
        Self::new(self.allow_host_io)
    }
}

impl std::fmt::Debug for NatStack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NatStack")
            .field("rx_queued", &self.rx_queue.len())
            .field("udp_flows", &self.udp_flows.len())
            .field("tcp_flows", &self.tcp_flows.len())
            .field("icmp_pending", &self.icmp_pending.len())
            .finish()
    }
}

fn nat_log(msg: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("PIL_NET_LOG").is_some()) {
        eprintln!("[nat] {msg}");
    }
}

impl NatStack {
    pub(crate) fn allows_host_io(&self) -> bool { self.allow_host_io }
    pub fn new(allow_host_io: bool) -> Self {
        Self {
            guest_mac: GUEST_MAC,
            rx_queue: VecDeque::new(),
            ip_id: 1,
            isn_seed: 0x1020_3040,
            udp_flows: HashMap::new(),
            tcp_flows: HashMap::new(),
            icmp_pending: Vec::new(),
            last_poll: Instant::now(),
            poll_skip: 0,
            allow_host_io,
        }
    }

    pub fn reset(&mut self) {
        self.guest_mac = GUEST_MAC;
        self.rx_queue.clear();
        self.ip_id = 1;
        self.udp_flows.clear();
        self.tcp_flows.clear();
        self.icmp_pending.clear();
        self.last_poll = Instant::now();
        self.poll_skip = 0;
    }

    pub fn peek_rx(&self) -> Option<&[u8]> {
        self.rx_queue.front().map(Vec::as_slice)
    }

    pub fn pop_rx(&mut self) -> Option<Vec<u8>> {
        self.rx_queue.pop_front()
    }

    pub fn has_rx(&self) -> bool {
        !self.rx_queue.is_empty()
    }

    /// Process one Ethernet frame transmitted by the guest NIC.
    pub fn tx_frame(&mut self, frame: &[u8]) {
        if frame.len() < 14 {
            return;
        }
        let mut src_mac = [0u8; 6];
        src_mac.copy_from_slice(&frame[6..12]);
        if src_mac != [0; 6] && src_mac[0] & 1 == 0 {
            self.guest_mac = src_mac;
        }
        let ethertype = u16::from_be_bytes([frame[12], frame[13]]);
        match ethertype {
            0x0806 => self.handle_arp(&frame[14..]),
            0x0800 => self.handle_ipv4(&frame[14..]),
            _ => {}
        }
    }

    /// Poll non-blocking host UDP, TCP, and ICMP probes and enqueue reply Ethernet frames.
    pub fn poll(&mut self, force: bool) {
        if !self.allow_host_io
            || (self.udp_flows.is_empty() && self.tcp_flows.is_empty() && self.icmp_pending.is_empty())
        {
            return;
        }
        // Poll host OS sockets at most once per ~4 ms while busy so active
        // downloads leave CPU headroom for the guest UI and avoid IRQ storms.
        if !force {
            if self.poll_skip > 0 {
                self.poll_skip -= 1;
                return;
            }
            self.poll_skip = 31;
            let now = Instant::now();
            if now.saturating_duration_since(self.last_poll) < Duration::from_millis(4) {
                return;
            }
            self.last_poll = now;
        } else {
            self.poll_skip = 0;
            self.last_poll = Instant::now();
        }
        let now = self.last_poll;
        // 1. Poll UDP sockets.
        let mut udp_replies = Vec::new();
        let mut buf = [0u8; 2048];
        self.udp_flows.retain(|&key, flow| {
            let mut active = now.saturating_duration_since(flow.last_used) < Duration::from_secs(60);
            for _ in 0..8 {
                match flow.socket.recv(&mut buf) {
                    Ok(n) if n > 0 => {
                        flow.last_used = now;
                        active = true;
                        udp_replies.push((key, buf[..n].to_vec()));
                    }
                    Err(ref e) if e.kind() == ErrorKind::WouldBlock => break,
                    _ => break,
                }
            }
            active
        });
        for ((gip, gport, rip, rport), payload) in udp_replies {
            self.send_udp(rip, rport, gip, gport, &payload);
        }

        // 2. Poll TCP connections.
        let mut tcp_events: Vec<(FlowKey, u8, u32, u32, Vec<u8>)> = Vec::new();
        let mut dead_keys = Vec::new();
        let mut rbuf = [0u8; TCP_MSS];
        for (&key, flow) in &mut self.tcp_flows {
            if now.saturating_duration_since(flow.last_used) > Duration::from_secs(120) {
                nat_log(&format!("TCP timeout :{} -> {:?}:{}", key.1, key.2, key.3));
                dead_keys.push(key);
                continue;
            }
            let transition = match &mut flow.state {
                TcpState::Connecting(rx) => match rx.try_recv() {
                    Ok(Ok(stream)) => {
                        let _ = stream.set_nonblocking(true);
                        let _ = stream.set_nodelay(true);
                        Some(Ok(stream))
                    }
                    Ok(Err(e)) => {
                        nat_log(&format!("TCP connect err :{} -> {:?}:{}: {e}", key.1, key.2, key.3));
                        Some(Err(()))
                    }
                    Err(mpsc::TryRecvError::Disconnected) => Some(Err(())),
                    Err(mpsc::TryRecvError::Empty) => None,
                },
                _ => None,
            };
            if let Some(res) = transition {
                match res {
                    Ok(stream) => {
                        flow.state = TcpState::Established(stream);
                        flow.last_used = now;
                        let seq = flow.our_seq;
                        flow.our_seq = flow.our_seq.wrapping_add(1);
                        flow.sent_base = flow.our_seq;
                        nat_log(&format!("TCP SYN+ACK :{} seq={seq} ack={}", key.1, flow.guest_next_seq));
                        tcp_events.push((key, 0x12, seq, flow.guest_next_seq, Vec::new())); // SYN+ACK
                        // Let the guest complete the 3-way handshake before reading host data.
                        continue;
                    }
                    Err(()) => {
                        tcp_events.push((key, 0x14, flow.our_seq, flow.guest_next_seq, Vec::new())); // RST+ACK
                        dead_keys.push(key);
                        continue;
                    }
                }
            }
            // Retransmission timeout (RTO) applies in both Established and Closing
            // states while unacknowledged host -> guest bytes remain in sent_buf.
            if matches!(flow.state, TcpState::Established(_) | TcpState::Closing)
                && !flow.sent_buf.is_empty()
                && self.rx_queue.len() + tcp_events.len() < 4
                && now.saturating_duration_since(flow.last_ack_or_tx) >= Duration::from_secs(1)
            {
                let n = flow.sent_buf.len().min(TCP_MSS);
                let seg: Vec<u8> = flow.sent_buf.iter().take(n).copied().collect();
                flow.last_ack_or_tx = now;
                flow.last_used = now;
                nat_log(&format!("TCP RTO retransmit :{} seq={} len={n}", key.1, flow.sent_base));
                tcp_events.push((key, 0x18, flow.sent_base, flow.guest_next_seq, seg));
                continue;
            }
            if let TcpState::Established(ref mut stream) = flow.state {
                // Flush any buffered guest -> host bytes.
                while !flow.tx_buf.is_empty() {
                    let (a, _) = flow.tx_buf.as_slices();
                    match stream.write(a) {
                        Ok(0) => break,
                        Ok(n) => {
                            nat_log(&format!("TCP host write :{} {n}B", key.1));
                            flow.tx_buf.drain(..n);
                            flow.last_used = now;
                        }
                        Err(ref e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) => {
                            nat_log(&format!("TCP host write err :{}: {e}", key.1));
                            tcp_events.push((key, 0x14, flow.our_seq, flow.guest_next_seq, Vec::new()));
                            dead_keys.push(key);
                            break;
                        }
                    }
                }
                if dead_keys.last() == Some(&key) {
                    continue;
                }
                if flow.guest_fin && flow.tx_buf.is_empty() {
                    let _ = stream.shutdown(std::net::Shutdown::Write);
                }
                // Read host -> guest bytes with backpressure: never read ahead when
                // rx_queue already has frames waiting for the guest's RX ring, so no
                // TCP segment is ever dropped.
                let mut rx_budget = 4usize.saturating_sub(self.rx_queue.len() + tcp_events.len());
                while rx_budget > 0 {
                    let in_flight = flow.our_seq.wrapping_sub(flow.guest_ack);
                    let wnd = u32::from(flow.guest_wnd).saturating_sub(in_flight);
                    let max_read = (wnd as usize).min(TCP_MSS);
                    if max_read == 0 {
                        // Zero-window probe: nudge the guest if its window stayed 0 for >1s.
                        if flow.guest_wnd == 0
                            && flow.sent_buf.is_empty()
                            && now.saturating_duration_since(flow.last_ack_or_tx) >= Duration::from_secs(1)
                        {
                            flow.last_ack_or_tx = now;
                            tcp_events.push((key, 0x10, flow.our_seq.wrapping_sub(1), flow.guest_next_seq, Vec::new()));
                        }
                        break;
                    }
                    match stream.read(&mut rbuf[..max_read]) {
                        Ok(0) => {
                            nat_log(&format!("TCP host EOF :{} seq={}", key.1, flow.our_seq));
                            let seq = flow.our_seq;
                            flow.our_seq = flow.our_seq.wrapping_add(1);
                            flow.our_fin = true;
                            flow.state = TcpState::Closing;
                            tcp_events.push((key, 0x11, seq, flow.guest_next_seq, Vec::new())); // FIN+ACK
                            break;
                        }
                        Ok(n) => {
                            flow.last_used = now;
                            if flow.sent_buf.is_empty() {
                                flow.last_ack_or_tx = now;
                            }
                            let seq = flow.our_seq;
                            flow.our_seq = flow.our_seq.wrapping_add(n as u32);
                            flow.sent_buf.extend(&rbuf[..n]);
                            nat_log(&format!("TCP RX :{} seq={seq} ack={} len={n} wnd={} inf={}", key.1, flow.guest_next_seq, flow.guest_wnd, flow.our_seq.wrapping_sub(flow.guest_ack)));
                            tcp_events.push((key, 0x18, seq, flow.guest_next_seq, rbuf[..n].to_vec())); // PSH+ACK
                            rx_budget -= 1;
                        }
                        Err(ref e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) => {
                            nat_log(&format!("TCP host read err :{}: {e}", key.1));
                            tcp_events.push((key, 0x14, flow.our_seq, flow.guest_next_seq, Vec::new()));
                            dead_keys.push(key);
                            break;
                        }
                    }
                }
            }
        }
        for key in dead_keys {
            self.tcp_flows.remove(&key);
        }
        for ((gip, gport, rip, rport), flags, seq, ack, data) in tcp_events {
            self.send_tcp(rip, rport, gip, gport, seq, ack, flags, &data);
        }

        // 3. Drain completed external ICMP echo probes.
        let mut icmp_replies = Vec::new();
        self.icmp_pending.retain(|entry| match entry.rx.try_recv() {
            Ok(true) => {
                icmp_replies.push((entry.src_ip, entry.dst_ip, entry.reply_body.clone()));
                false
            }
            Ok(false) | Err(mpsc::TryRecvError::Disconnected) => false,
            Err(mpsc::TryRecvError::Empty) => true,
        });
        for (src_ip, dst_ip, reply_body) in icmp_replies {
            nat_log(&format!("ICMP echo reply {dst_ip:?} -> {src_ip:?} ({} bytes)", reply_body.len()));
            self.send_ipv4(self.guest_mac, dst_ip, src_ip, 1, &reply_body);
        }
    }

    fn push_eth(&mut self, dst_mac: [u8; 6], ethertype: u16, payload: &[u8]) {
        if self.rx_queue.len() >= 256 {
            return;
        }
        let len = (14 + payload.len()).max(60);
        let mut frame = vec![0u8; len];
        frame[0..6].copy_from_slice(&dst_mac);
        frame[6..12].copy_from_slice(&GATEWAY_MAC);
        frame[12..14].copy_from_slice(&ethertype.to_be_bytes());
        frame[14..14 + payload.len()].copy_from_slice(payload);
        self.rx_queue.push_back(frame);
    }

    fn handle_arp(&mut self, pkt: &[u8]) {
        if pkt.len() < 28 {
            return;
        }
        let htype = u16::from_be_bytes([pkt[0], pkt[1]]);
        let ptype = u16::from_be_bytes([pkt[2], pkt[3]]);
        let op = u16::from_be_bytes([pkt[6], pkt[7]]);
        if htype != 1 || ptype != 0x0800 || op != 1 {
            return;
        }
        let tpa = [pkt[24], pkt[25], pkt[26], pkt[27]];
        if tpa != GATEWAY_IP && tpa != DNS_IP {
            return;
        }
        let mut sha = [0u8; 6];
        sha.copy_from_slice(&pkt[8..14]);
        let spa = [pkt[14], pkt[15], pkt[16], pkt[17]];
        let mut reply = [0u8; 28];
        reply[0..2].copy_from_slice(&1u16.to_be_bytes());
        reply[2..4].copy_from_slice(&0x0800u16.to_be_bytes());
        reply[4] = 6;
        reply[5] = 4;
        reply[6..8].copy_from_slice(&2u16.to_be_bytes()); // ARP reply
        reply[8..14].copy_from_slice(&GATEWAY_MAC);
        reply[14..18].copy_from_slice(&tpa);
        reply[18..24].copy_from_slice(&sha);
        reply[24..28].copy_from_slice(&spa);
        self.push_eth(sha, 0x0806, &reply);
    }

    fn handle_ipv4(&mut self, pkt: &[u8]) {
        if pkt.len() < 20 || (pkt[0] >> 4) != 4 {
            return;
        }
        let ihl = usize::from(pkt[0] & 0x0f) * 4;
        let total_len = usize::from(u16::from_be_bytes([pkt[2], pkt[3]]));
        if ihl < 20 || total_len < ihl || total_len > pkt.len() {
            return;
        }
        let proto = pkt[9];
        let src_ip = [pkt[12], pkt[13], pkt[14], pkt[15]];
        let dst_ip = [pkt[16], pkt[17], pkt[18], pkt[19]];
        let body = &pkt[ihl..total_len];
        match proto {
            1 => self.handle_icmp(src_ip, dst_ip, body),
            6 => self.handle_tcp(src_ip, dst_ip, body),
            17 => self.handle_udp(src_ip, dst_ip, body),
            _ => {}
        }
    }

    fn send_ipv4(&mut self, dst_mac: [u8; 6], src_ip: [u8; 4], dst_ip: [u8; 4], proto: u8, payload: &[u8]) {
        let total = 20 + payload.len();
        if total > 1500 {
            return;
        }
        let mut pkt = vec![0u8; total];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&(total as u16).to_be_bytes());
        self.ip_id = self.ip_id.wrapping_add(1);
        pkt[4..6].copy_from_slice(&self.ip_id.to_be_bytes());
        pkt[6..8].copy_from_slice(&0x4000u16.to_be_bytes()); // DF
        pkt[8] = 64; // TTL
        pkt[9] = proto;
        pkt[12..16].copy_from_slice(&src_ip);
        pkt[16..20].copy_from_slice(&dst_ip);
        let csum = internet_checksum(&pkt[..20]);
        pkt[10..12].copy_from_slice(&csum.to_be_bytes());
        pkt[20..].copy_from_slice(payload);
        self.push_eth(dst_mac, 0x0800, &pkt);
    }

    fn handle_icmp(&mut self, src_ip: [u8; 4], dst_ip: [u8; 4], body: &[u8]) {
        if body.len() < 8 || body[0] != 8 {
            return;
        }
        let mut reply = body.to_vec();
        reply[0] = 0; // Echo reply
        reply[1] = 0;
        reply[2] = 0;
        reply[3] = 0;
        let csum = internet_checksum(&reply);
        reply[2..4].copy_from_slice(&csum.to_be_bytes());
        if dst_ip == GATEWAY_IP || dst_ip == DNS_IP {
            self.send_ipv4(self.guest_mac, dst_ip, src_ip, 1, &reply);
            return;
        }
        if !self.allow_host_io
            || body.len() > 1480
            || self.icmp_pending.len() >= MAX_ICMP_IN_FLIGHT
            || (dst_ip[0] == 10 && dst_ip[1] == 0 && dst_ip[2] == 2)
            || dst_ip == [0, 0, 0, 0]
            || dst_ip == [255, 255, 255, 255]
            || (dst_ip[0] & 0xf0) == 0xe0
        {
            return;
        }
        let payload = body[8..].to_vec();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let ok = host_icmp_echo(dst_ip, &payload, 2000);
            let _ = tx.send(ok);
        });
        self.icmp_pending.push(IcmpPending {
            src_ip,
            dst_ip,
            reply_body: reply,
            rx,
        });
        self.poll_skip = 0;
    }

    fn handle_udp(&mut self, src_ip: [u8; 4], dst_ip: [u8; 4], body: &[u8]) {
        if body.len() < 8 {
            return;
        }
        let src_port = u16::from_be_bytes([body[0], body[1]]);
        let dst_port = u16::from_be_bytes([body[2], body[3]]);
        let ulen = usize::from(u16::from_be_bytes([body[4], body[5]]));
        if ulen < 8 || ulen > body.len() {
            return;
        }
        let data = &body[8..ulen];
        if dst_port == 67 && src_port == 68 {
            self.handle_dhcp(data);
            return;
        }
        if !self.allow_host_io {
            return;
        }
        let host_ip = if dst_ip == DNS_IP && dst_port == 53 { UPSTREAM_DNS } else { dst_ip };
        if dst_port == 53 {
            nat_log(&format!("DNS query {src_ip:?}:{src_port} -> {dst_ip:?}:53 ({} bytes)", data.len()));
        }
        if (host_ip[0] == 10 && host_ip[1] == 0 && host_ip[2] == 2)
            || host_ip == [255, 255, 255, 255]
            || (host_ip[0] & 0xf0) == 0xe0
        {
            return;
        }
        let key = (src_ip, src_port, dst_ip, dst_port);
        let now = Instant::now();
        if !self.udp_flows.contains_key(&key) {
            if self.udp_flows.len() >= MAX_UDP_FLOWS {
                if let Some(&oldest) = self.udp_flows.iter().min_by_key(|(_, f)| f.last_used).map(|(k, _)| k) {
                    self.udp_flows.remove(&oldest);
                }
            }
            let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return; };
            let _ = sock.set_nonblocking(true);
            let target = SocketAddrV4::new(Ipv4Addr::from(host_ip), dst_port);
            if sock.connect(target).is_err() {
                return;
            }
            self.udp_flows.insert(key, UdpFlow { socket: sock, last_used: now });
        }
        if let Some(flow) = self.udp_flows.get_mut(&key) {
            flow.last_used = now;
            let _ = flow.socket.send(data);
        }
    }

    fn send_udp(&mut self, src_ip: [u8; 4], src_port: u16, dst_ip: [u8; 4], dst_port: u16, data: &[u8]) {
        let ulen = 8 + data.len();
        let mut udp = vec![0u8; ulen];
        udp[0..2].copy_from_slice(&src_port.to_be_bytes());
        udp[2..4].copy_from_slice(&dst_port.to_be_bytes());
        udp[4..6].copy_from_slice(&(ulen as u16).to_be_bytes());
        udp[8..].copy_from_slice(data);
        let csum = pseudo_checksum(src_ip, dst_ip, 17, &udp);
        udp[6..8].copy_from_slice(&(if csum == 0 { 0xffff } else { csum }).to_be_bytes());
        let dst_mac = if dst_ip == [255, 255, 255, 255] { [0xff; 6] } else { self.guest_mac };
        self.send_ipv4(dst_mac, src_ip, dst_ip, 17, &udp);
    }

    fn handle_dhcp(&mut self, pkt: &[u8]) {
        if pkt.len() < 240 || pkt[0] != 1 {
            return;
        }
        if pkt[236..240] != [99, 130, 83, 99] {
            return;
        }
        let mut msg_type = 0u8;
        let mut i = 240;
        while i < pkt.len() {
            let opt = pkt[i];
            if opt == 255 {
                break;
            }
            if opt == 0 {
                i += 1;
                continue;
            }
            if i + 1 >= pkt.len() {
                break;
            }
            let len = usize::from(pkt[i + 1]);
            if i + 2 + len > pkt.len() {
                break;
            }
            if opt == 53 && len >= 1 {
                msg_type = pkt[i + 2];
            }
            i += 2 + len;
        }
        let reply_type = match msg_type {
            1 => 2u8, // DISCOVER -> OFFER
            3 => 5u8, // REQUEST -> ACK
            _ => return,
        };
        match reply_type {
            2 => nat_log("DHCP DISCOVER -> OFFER 10.0.2.15"),
            5 => nat_log("DHCP REQUEST -> ACK 10.0.2.15"),
            _ => {}
        }
        let mut resp = vec![0u8; 300];
        resp[0] = 2; // BOOTREPLY
        resp[1] = 1; // Ethernet
        resp[2] = 6; // HLEN
        resp[4..8].copy_from_slice(&pkt[4..8]); // XID
        resp[10..12].copy_from_slice(&pkt[10..12]); // FLAGS
        resp[16..20].copy_from_slice(&GUEST_IP); // YIADDR
        resp[20..24].copy_from_slice(&GATEWAY_IP); // SIADDR
        resp[28..34].copy_from_slice(&pkt[28..34]); // CHADDR
        resp[236..240].copy_from_slice(&[99, 130, 83, 99]); // Magic cookie
        let opts: &[u8] = &[
            53, 1, reply_type,
            54, 4, GATEWAY_IP[0], GATEWAY_IP[1], GATEWAY_IP[2], GATEWAY_IP[3],
            51, 4, 0x00, 0x01, 0x51, 0x80, // 86400s lease
            1, 4, SUBNET_MASK[0], SUBNET_MASK[1], SUBNET_MASK[2], SUBNET_MASK[3],
            3, 4, GATEWAY_IP[0], GATEWAY_IP[1], GATEWAY_IP[2], GATEWAY_IP[3],
            6, 4, DNS_IP[0], DNS_IP[1], DNS_IP[2], DNS_IP[3],
            255,
        ];
        resp[240..240 + opts.len()].copy_from_slice(opts);
        let broadcast = u16::from_be_bytes([pkt[10], pkt[11]]) & 0x8000 != 0;
        let dst_ip = if broadcast { [255, 255, 255, 255] } else { GUEST_IP };
        self.send_udp(GATEWAY_IP, 67, dst_ip, 68, &resp);
    }

    fn handle_tcp(&mut self, src_ip: [u8; 4], dst_ip: [u8; 4], body: &[u8]) {
        if body.len() < 20 {
            return;
        }
        let src_port = u16::from_be_bytes([body[0], body[1]]);
        let dst_port = u16::from_be_bytes([body[2], body[3]]);
        let seq = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
        let ack = u32::from_be_bytes([body[8], body[9], body[10], body[11]]);
        let data_off = usize::from(body[12] >> 4) * 4;
        if data_off < 20 || data_off > body.len() {
            return;
        }
        let flags = body[13];
        let wnd = u16::from_be_bytes([body[14], body[15]]);
        let payload = &body[data_off..];
        let key = (src_ip, src_port, dst_ip, dst_port);
        let now = Instant::now();

        if flags & 0x04 != 0 {
            // RST
            self.tcp_flows.remove(&key);
            return;
        }
        if flags & 0x02 != 0 && flags & 0x10 == 0 {
            // Allow immediate port reuse if the previous flow already finished closing;
            // ignore retransmitted SYN while a connection is active or connecting.
            if let Some(existing) = self.tcp_flows.get(&key) {
                if existing.our_fin && existing.guest_fin {
                    self.tcp_flows.remove(&key);
                } else {
                    return;
                }
            }
            // SYN (new connection)
            nat_log(&format!("TCP SYN {src_ip:?}:{src_port} -> {dst_ip:?}:{dst_port}"));
            if !self.allow_host_io || (dst_ip[0] == 10 && dst_ip[1] == 0 && dst_ip[2] == 2) {
                self.send_tcp(dst_ip, dst_port, src_ip, src_port, 0, seq.wrapping_add(1), 0x14, &[]);
                return;
            }
            if self.tcp_flows.len() >= MAX_TCP_FLOWS {
                if let Some(&oldest) = self.tcp_flows.iter().min_by_key(|(_, f)| f.last_used).map(|(k, _)| k) {
                    self.tcp_flows.remove(&oldest);
                }
            }
            let (tx, rx) = mpsc::channel();
            let target = SocketAddrV4::new(Ipv4Addr::from(dst_ip), dst_port);
            std::thread::spawn(move || {
                let res = TcpStream::connect_timeout(&target.into(), Duration::from_secs(5));
                let _ = tx.send(res);
            });
            self.isn_seed = self.isn_seed.wrapping_add(64001);
            self.tcp_flows.insert(key, TcpFlow {
                state: TcpState::Connecting(rx),
                guest_next_seq: seq.wrapping_add(1),
                our_seq: self.isn_seed,
                guest_ack: self.isn_seed,
                guest_wnd: wnd.max(1460),
                tx_buf: VecDeque::new(),
                sent_base: self.isn_seed,
                sent_buf: VecDeque::new(),
                dup_acks: 0,
                guest_fin: false,
                our_fin: false,
                last_ack_or_tx: now,
                last_used: now,
            });
            return;
        }

        let Some(flow) = self.tcp_flows.get_mut(&key) else {
            nat_log(&format!("TCP TX unknown :{src_port} f={flags:02x} seq={seq} ack={ack} len={}", payload.len()));
            // Ignore bare ACKs for already-closed flows; only RST active data/FIN.
            if flags & 0x04 == 0 && (!payload.is_empty() || flags & 0x01 != 0) {
                self.send_tcp(dst_ip, dst_port, src_ip, src_port, ack, seq.wrapping_add(payload.len() as u32), 0x04, &[]);
            }
            return;
        };
        nat_log(&format!("TCP TX :{src_port} f={flags:02x} seq={seq} ack={ack} wnd={wnd} len={} (our_seq={})", payload.len(), flow.our_seq));
        flow.last_used = now;
        let mut retransmit: Option<(u32, Vec<u8>)> = None;
        if flags & 0x10 != 0 {
            let advance = ack.wrapping_sub(flow.sent_base) as usize;
            if advance > 0 && advance <= flow.sent_buf.len() {
                flow.sent_buf.drain(..advance);
                flow.sent_base = ack;
                flow.guest_ack = ack;
                flow.dup_acks = 0;
                flow.last_ack_or_tx = now;
            } else if flow.our_fin && advance == flow.sent_buf.len() + 1 {
                flow.sent_buf.clear();
                flow.sent_base = ack;
                flow.guest_ack = ack;
                flow.dup_acks = 0;
                flow.last_ack_or_tx = now;
            } else if flow.our_fin && flow.sent_buf.is_empty() && ack == flow.our_seq {
                flow.sent_base = ack;
                flow.guest_ack = ack;
                flow.dup_acks = 0;
                flow.last_ack_or_tx = now;
            } else if ack == flow.sent_base {
                flow.guest_ack = ack;
                if !flow.sent_buf.is_empty() && payload.is_empty() {
                    flow.dup_acks = flow.dup_acks.saturating_add(1);
                    if flow.dup_acks == 3 {
                        let n = flow.sent_buf.len().min(TCP_MSS);
                        let seg: Vec<u8> = flow.sent_buf.iter().take(n).copied().collect();
                        nat_log(&format!("TCP fast-retransmit :{src_port} seq={} len={n}", flow.sent_base));
                        retransmit = Some((flow.sent_base, seg));
                        flow.dup_acks = 0;
                        flow.last_ack_or_tx = now;
                    }
                }
            }
        }
        flow.guest_wnd = wnd;

        let mut need_ack = false;
        let mut flush_now = false;
        if !payload.is_empty() {
            if seq == flow.guest_next_seq {
                flow.guest_next_seq = flow.guest_next_seq.wrapping_add(payload.len() as u32);
                flow.tx_buf.extend(payload);
                flush_now = true;
            }
            need_ack = true;
        }
        if flags & 0x01 != 0 && !flow.guest_fin && seq.wrapping_add(payload.len() as u32) == flow.guest_next_seq {
            // Guest FIN (half-close): ACK the FIN and shut down our write half
            // to the host, but keep the flow Established so host -> guest data
            // can still finish streaming until host EOF.
            flow.guest_fin = true;
            flow.guest_next_seq = flow.guest_next_seq.wrapping_add(1);
            need_ack = true;
            if let TcpState::Established(ref stream) = flow.state {
                if flow.tx_buf.is_empty() {
                    let _ = stream.shutdown(std::net::Shutdown::Write);
                }
            }
        }
        let done = flow.our_fin && flow.guest_fin && flow.sent_buf.is_empty() && flow.guest_ack == flow.our_seq;
        let (our_seq, guest_next) = (flow.our_seq, flow.guest_next_seq);
        if let Some((rseq, seg)) = retransmit {
            self.send_tcp(dst_ip, dst_port, src_ip, src_port, rseq, guest_next, 0x18, &seg);
        } else if need_ack {
            self.send_tcp(dst_ip, dst_port, src_ip, src_port, our_seq, guest_next, 0x10, &[]);
        }
        if done {
            self.tcp_flows.remove(&key);
        }
        if flush_now {
            self.poll_skip = 0;
        }
    }

    fn send_tcp(
        &mut self,
        src_ip: [u8; 4],
        src_port: u16,
        dst_ip: [u8; 4],
        dst_port: u16,
        seq: u32,
        ack: u32,
        flags: u8,
        data: &[u8],
    ) {
        let hdr_len = if flags & 0x02 != 0 { 24 } else { 20 };
        let mut tcp = vec![0u8; hdr_len + data.len()];
        tcp[0..2].copy_from_slice(&src_port.to_be_bytes());
        tcp[2..4].copy_from_slice(&dst_port.to_be_bytes());
        tcp[4..8].copy_from_slice(&seq.to_be_bytes());
        tcp[8..12].copy_from_slice(&ack.to_be_bytes());
        tcp[12] = ((hdr_len / 4) as u8) << 4;
        tcp[13] = flags;
        tcp[14..16].copy_from_slice(&TCP_WINDOW.to_be_bytes());
        if flags & 0x02 != 0 {
            let mss = TCP_MSS as u16;
            tcp[20] = 0x02;
            tcp[21] = 0x04;
            tcp[22..24].copy_from_slice(&mss.to_be_bytes());
        }
        tcp[hdr_len..].copy_from_slice(data);
        let csum = pseudo_checksum(src_ip, dst_ip, 6, &tcp);
        tcp[16..18].copy_from_slice(&csum.to_be_bytes());
        self.send_ipv4(self.guest_mac, src_ip, dst_ip, 6, &tcp);
    }
}

fn host_icmp_echo(dst_ip: [u8; 4], payload: &[u8], timeout_ms: u32) -> bool {
    #[cfg(windows)]
    {
        use core::ffi::c_void;
        #[link(name = "iphlpapi")]
        extern "system" {
            fn IcmpCreateFile() -> *mut c_void;
            fn IcmpCloseHandle(icmp_handle: *mut c_void) -> i32;
            fn IcmpSendEcho(
                icmp_handle: *mut c_void,
                destination_address: u32,
                request_data: *const u8,
                request_size: u16,
                request_options: *const c_void,
                reply_buffer: *mut u8,
                reply_size: u32,
                timeout: u32,
            ) -> u32;
        }
        let invalid = (-1isize) as *mut c_void;
        let handle = unsafe { IcmpCreateFile() };
        if handle.is_null() || handle == invalid {
            return false;
        }
        let mut reply_buf = vec![0u8; 64 + payload.len() + 64];
        let req_ptr = if payload.is_empty() { std::ptr::null() } else { payload.as_ptr() };
        let req_len = u16::try_from(payload.len()).unwrap_or(0);
        let addr = u32::from_ne_bytes(dst_ip);
        let replies = unsafe {
            IcmpSendEcho(
                handle,
                addr,
                req_ptr,
                req_len,
                std::ptr::null(),
                reply_buf.as_mut_ptr(),
                reply_buf.len() as u32,
                timeout_ms,
            )
        };
        unsafe {
            IcmpCloseHandle(handle);
        }
        // IP_STATUS sits at offset 4 in both ICMP_ECHO_REPLY and ICMP_ECHO_REPLY32.
        replies > 0 && u32::from_ne_bytes([reply_buf[4], reply_buf[5], reply_buf[6], reply_buf[7]]) == 0
    }
    #[cfg(target_os = "linux")]
    {
        #[repr(C)]
        struct SockAddrIn {
            sin_family: u16,
            sin_port: u16,
            sin_addr: [u8; 4],
            sin_zero: [u8; 8],
        }
        #[repr(C)]
        struct PollFd {
            fd: i32,
            events: i16,
            revents: i16,
        }
        extern "C" {
            fn socket(domain: i32, sock_type: i32, protocol: i32) -> i32;
            fn sendto(
                fd: i32,
                buf: *const u8,
                len: usize,
                flags: i32,
                dest_addr: *const SockAddrIn,
                addrlen: u32,
            ) -> isize;
            fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
            fn recv(fd: i32, buf: *mut u8, len: usize, flags: i32) -> isize;
            fn close(fd: i32) -> i32;
        }
        let fd = unsafe { socket(2, 2, 1) }; // AF_INET, SOCK_DGRAM, IPPROTO_ICMP
        if fd < 0 {
            return false;
        }
        let mut req = Vec::with_capacity(8 + payload.len());
        req.extend_from_slice(&[8, 0, 0, 0, 0, 1, 0, 1]);
        req.extend_from_slice(payload);
        let csum = internet_checksum(&req);
        req[2..4].copy_from_slice(&csum.to_be_bytes());
        let addr = SockAddrIn {
            sin_family: 2,
            sin_port: 0,
            sin_addr: dst_ip,
            sin_zero: [0; 8],
        };
        let sent = unsafe {
            sendto(
                fd,
                req.as_ptr(),
                req.len(),
                0,
                &addr,
                std::mem::size_of::<SockAddrIn>() as u32,
            )
        };
        let mut ok = false;
        if sent == req.len() as isize {
            let mut pfd = PollFd { fd, events: 1, revents: 0 }; // POLLIN
            let ready = unsafe { poll(&mut pfd, 1, timeout_ms.min(i32::MAX as u32) as i32) };
            if ready > 0 && pfd.revents & 1 != 0 {
                let mut rbuf = vec![0u8; 8 + payload.len() + 64];
                let n = unsafe { recv(fd, rbuf.as_mut_ptr(), rbuf.len(), 0) };
                ok = n >= 8 && rbuf[0] == 0;
            }
        }
        unsafe {
            close(fd);
        }
        ok
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (dst_ip, payload, timeout_ms);
        false
    }
}

fn internet_checksum(data: &[u8]) -> u16 {
    let mut sum = 0u32;
    let mut i = 0;
    while i + 1 < data.len() {
        sum += u32::from(u16::from_be_bytes([data[i], data[i + 1]]));
        i += 2;
    }
    if i < data.len() {
        sum += u32::from(data[i]) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn pseudo_checksum(src_ip: [u8; 4], dst_ip: [u8; 4], proto: u8, payload: &[u8]) -> u16 {
    let mut sum = 0u32;
    sum += u32::from(u16::from_be_bytes([src_ip[0], src_ip[1]]));
    sum += u32::from(u16::from_be_bytes([src_ip[2], src_ip[3]]));
    sum += u32::from(u16::from_be_bytes([dst_ip[0], dst_ip[1]]));
    sum += u32::from(u16::from_be_bytes([dst_ip[2], dst_ip[3]]));
    sum += u32::from(proto);
    sum += payload.len() as u32;
    let mut i = 0;
    while i + 1 < payload.len() {
        sum += u32::from(u16::from_be_bytes([payload[i], payload[i + 1]]));
        i += 2;
    }
    if i < payload.len() {
        sum += u32::from(payload[i]) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_ipv4_udp(src_ip: [u8; 4], src_port: u16, dst_ip: [u8; 4], dst_port: u16, data: &[u8]) -> Vec<u8> {
        let ulen = 8 + data.len();
        let total = 20 + ulen;
        let mut pkt = vec![0u8; total];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&(total as u16).to_be_bytes());
        pkt[8] = 64;
        pkt[9] = 17;
        pkt[12..16].copy_from_slice(&src_ip);
        pkt[16..20].copy_from_slice(&dst_ip);
        pkt[20..22].copy_from_slice(&src_port.to_be_bytes());
        pkt[22..24].copy_from_slice(&dst_port.to_be_bytes());
        pkt[24..26].copy_from_slice(&(ulen as u16).to_be_bytes());
        pkt[28..].copy_from_slice(data);
        pkt
    }

    fn build_ipv4_tcp(src_ip: [u8; 4], src_port: u16, dst_ip: [u8; 4], dst_port: u16, seq: u32, ack: u32, flags: u8) -> Vec<u8> {
        let mut pkt = vec![0u8; 40];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&40u16.to_be_bytes());
        pkt[8] = 64;
        pkt[9] = 6;
        pkt[12..16].copy_from_slice(&src_ip);
        pkt[16..20].copy_from_slice(&dst_ip);
        pkt[20..22].copy_from_slice(&src_port.to_be_bytes());
        pkt[22..24].copy_from_slice(&dst_port.to_be_bytes());
        pkt[24..28].copy_from_slice(&seq.to_be_bytes());
        pkt[28..32].copy_from_slice(&ack.to_be_bytes());
        pkt[32] = 0x50;
        pkt[33] = flags;
        pkt[34..36].copy_from_slice(&TCP_WINDOW.to_be_bytes());
        pkt
    }

    #[test]
    fn syn_ack_includes_mss_option_and_valid_checksum() {
        let mut nat = NatStack::new(false);
        nat.send_tcp([93, 184, 216, 34], 80, GUEST_IP, 12345, 1000, 2000, 0x12, &[]);
        let frame = nat.pop_rx().unwrap();
        let ip = &frame[14..];
        let total = u16::from_be_bytes([ip[2], ip[3]]) as usize;
        assert_eq!(total, 44); // 20 IP + 24 TCP
        let tcp = &ip[20..total];
        assert_eq!(tcp[12], 0x60);
        assert_eq!(&tcp[20..24], &[0x02, 0x04, (TCP_MSS >> 8) as u8, (TCP_MSS & 0xff) as u8]);
        assert_eq!(pseudo_checksum([93, 184, 216, 34], GUEST_IP, 6, tcp), 0);
    }

    #[test]
    fn combined_data_and_fin_ack_drains_and_closes_flow() {
        let mut nat = NatStack::new(false);
        let rip = [1, 2, 3, 4];
        let key = (GUEST_IP, 40000, rip, 80);
        let now = Instant::now();
        let mut sent_buf = VecDeque::new();
        sent_buf.extend(b"hello");
        nat.tcp_flows.insert(key, TcpFlow {
            state: TcpState::Closing,
            guest_next_seq: 101,
            our_seq: 206, // 200 + 5 bytes + 1 FIN
            guest_ack: 200,
            guest_wnd: TCP_WINDOW,
            tx_buf: VecDeque::new(),
            sent_base: 200,
            sent_buf,
            dup_acks: 0,
            guest_fin: true,
            our_fin: true,
            last_ack_or_tx: now,
            last_used: now,
        });
        let ack_pkt = build_ipv4_tcp(GUEST_IP, 40000, rip, 80, 101, 206, 0x10);
        nat.handle_ipv4(&ack_pkt);
        assert!(!nat.tcp_flows.contains_key(&key));
    }

    #[test]
    fn udp_broadcast_and_multicast_do_not_open_flows() {
        let mut nat = NatStack::new(true);
        let bcast = build_ipv4_udp(GUEST_IP, 137, [255, 255, 255, 255], 137, b"nbns");
        let mcast = build_ipv4_udp(GUEST_IP, 5353, [224, 0, 0, 251], 5353, b"mdns");
        nat.handle_ipv4(&bcast);
        nat.handle_ipv4(&mcast);
        assert!(nat.udp_flows.is_empty());
    }

    fn build_ipv4_icmp_echo(src_ip: [u8; 4], dst_ip: [u8; 4], id: u16, seq: u16, payload: &[u8]) -> Vec<u8> {
        let icmp_len = 8 + payload.len();
        let total = 20 + icmp_len;
        let mut pkt = vec![0u8; total];
        pkt[0] = 0x45;
        pkt[2..4].copy_from_slice(&(total as u16).to_be_bytes());
        pkt[8] = 64;
        pkt[9] = 1;
        pkt[12..16].copy_from_slice(&src_ip);
        pkt[16..20].copy_from_slice(&dst_ip);
        pkt[20] = 8; // Echo request
        pkt[24..26].copy_from_slice(&id.to_be_bytes());
        pkt[26..28].copy_from_slice(&seq.to_be_bytes());
        pkt[28..].copy_from_slice(payload);
        let csum = internet_checksum(&pkt[20..]);
        pkt[22..24].copy_from_slice(&csum.to_be_bytes());
        pkt
    }

    #[test]
    fn icmp_gateway_replies_offline_and_external_drains_cleanly() {
        let mut nat = NatStack::new(false);
        // Gateway and DNS still echo synchronously even with allow_host_io = false.
        for target in [GATEWAY_IP, DNS_IP] {
            let req = build_ipv4_icmp_echo(GUEST_IP, target, 0x1234, 0x0007, b"ping!");
            nat.handle_ipv4(&req);
            let frame = nat.pop_rx().unwrap();
            let ip = &frame[14..];
            assert_eq!(&ip[12..16], &target);
            assert_eq!(&ip[16..20], &GUEST_IP);
            assert_eq!(ip[9], 1);
            let total = u16::from_be_bytes([ip[2], ip[3]]) as usize;
            let icmp = &ip[20..total];
            assert_eq!(icmp[0], 0);
            assert_eq!(&icmp[4..8], &[0x12, 0x34, 0x00, 0x07]);
            assert_eq!(&icmp[8..], b"ping!");
            assert_eq!(internet_checksum(icmp), 0);
        }
        // External echo ignored when offline.
        let ext = build_ipv4_icmp_echo(GUEST_IP, [8, 8, 8, 8], 0xabcd, 1, b"abc");
        nat.handle_ipv4(&ext);
        assert!(nat.icmp_pending.is_empty());
        assert!(nat.pop_rx().is_none());

        // Synthetic pending probes emit valid Echo Reply on Ok(true) and drop Ok(false)/Disconnected.
        let mut online = NatStack::new(true);
        let (tx_ok, rx_ok) = mpsc::channel();
        let (tx_timeout, rx_timeout) = mpsc::channel();
        let (tx_disc, rx_disc) = mpsc::channel();
        let mut reply_body = vec![0u8; 11];
        reply_body[4..8].copy_from_slice(&[0xaa, 0xbb, 0x00, 0x02]);
        reply_body[8..].copy_from_slice(b"xyz");
        let csum = internet_checksum(&reply_body);
        reply_body[2..4].copy_from_slice(&csum.to_be_bytes());
        online.icmp_pending.push(IcmpPending { src_ip: GUEST_IP, dst_ip: [1, 1, 1, 1], reply_body, rx: rx_ok });
        online.icmp_pending.push(IcmpPending { src_ip: GUEST_IP, dst_ip: [8, 8, 8, 8], reply_body: vec![0; 8], rx: rx_timeout });
        online.icmp_pending.push(IcmpPending { src_ip: GUEST_IP, dst_ip: [9, 9, 9, 9], reply_body: vec![0; 8], rx: rx_disc });
        tx_ok.send(true).unwrap();
        tx_timeout.send(false).unwrap();
        drop(tx_disc);
        online.poll(true);
        assert!(online.icmp_pending.is_empty());
        let frame = online.pop_rx().unwrap();
        let ip = &frame[14..];
        assert_eq!(&ip[12..16], &[1, 1, 1, 1]);
        assert_eq!(&ip[16..20], &GUEST_IP);
        let total = u16::from_be_bytes([ip[2], ip[3]]) as usize;
        let icmp = &ip[20..total];
        assert_eq!(icmp[0], 0);
        assert_eq!(&icmp[4..8], &[0xaa, 0xbb, 0x00, 0x02]);
        assert_eq!(&icmp[8..], b"xyz");
        assert_eq!(internet_checksum(icmp), 0);
        assert!(online.pop_rx().is_none());
    }

    #[test]
    fn icmp_filters_internal_unspecified_broadcast_and_multicast() {
        let mut nat = NatStack::new(true);
        for blocked in [[10, 0, 2, 99], [0, 0, 0, 0], [255, 255, 255, 255], [224, 0, 0, 1]] {
            let pkt = build_ipv4_icmp_echo(GUEST_IP, blocked, 1, 1, b"nope");
            nat.handle_ipv4(&pkt);
        }
        assert!(nat.icmp_pending.is_empty());
        assert!(nat.pop_rx().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn icmp_loopback_forwards_via_iphlpapi() {
        assert!(host_icmp_echo([127, 0, 0, 1], b"pil-icmp-test", 2000));
    }
}
