use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use crate::config::{Config, IpVersion};

const DNS_PORT: u16 = 53;
const MAX_DNS_MESSAGE: usize = 65_535;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Protocol {
    Udp,
    Tcp,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DnsServer {
    pub protocol: Protocol,
    pub address: SocketAddr,
    pub label: String,
}

pub struct Answer {
    pub ip: IpAddr,
    pub elapsed: Duration,
    pub server: String,
}

pub fn parse_server(raw: &str) -> Result<DnsServer, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("DNS server cannot be empty".into());
    }
    let (protocol, endpoint) = if let Some(rest) = raw.strip_prefix("udp://") {
        (Protocol::Udp, rest)
    } else if let Some(rest) = raw.strip_prefix("tcp://") {
        (Protocol::Tcp, rest)
    } else if raw.contains("://") {
        return Err(format!(
            "unsupported DNS protocol in {raw}; use udp:// or tcp://"
        ));
    } else {
        (Protocol::Udp, raw)
    };

    let address = parse_endpoint(endpoint).ok_or_else(|| {
        format!("invalid DNS server {raw}; use 1.1.1.1, [::1]:53 or tcp://1.1.1.1:53")
    })?;
    Ok(DnsServer {
        protocol,
        address,
        label: raw.to_string(),
    })
}

fn parse_endpoint(raw: &str) -> Option<SocketAddr> {
    if let Ok(ip) = raw.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, DNS_PORT));
    }
    if let Ok(address) = raw.parse::<SocketAddr>() {
        return Some(address);
    }
    // Bracketed IPv6 without a port: [2001:db8::1]
    if raw.starts_with('[') && raw.ends_with(']') {
        let ip = raw[1..raw.len() - 1].parse().ok()?;
        return Some(SocketAddr::new(ip, DNS_PORT));
    }
    None
}

pub fn validate_hostname(name: &str) -> Result<(), String> {
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.is_empty() || name.len() > 253 || name.contains("..") {
        return Err(format!("invalid hostname: {name}"));
    }
    if name.parse::<IpAddr>().is_ok() {
        return Err("hostname must be a DNS name, not an IP address".into());
    }
    for label in name.split('.') {
        if label.is_empty()
            || label.len() > 63
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || label.starts_with('-')
            || label.ends_with('-')
        {
            return Err(format!("invalid hostname label in {name}"));
        }
    }
    Ok(())
}

pub fn resolve_all(config: &Config, modes: &[IpVersion]) -> Vec<Answer> {
    let mut servers = Vec::new();
    for raw in &config.dns_servers {
        match parse_server(raw) {
            Ok(server) => servers.push(server),
            Err(error) => {
                log_warn!("{error}");
            }
        }
    }

    let results = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for server in &servers {
            for mode in modes {
                handles.push((
                    server,
                    *mode,
                    scope.spawn(move || {
                        query_server(server, &config.hostname, *mode, config.timeout())
                    }),
                ));
            }
        }
        handles
            .into_iter()
            .map(|(server, mode, handle)| (server, mode, handle.join()))
            .collect::<Vec<_>>()
    });

    let mut answers = Vec::new();
    for (server, mode, result) in results {
        match result {
            Ok(Ok((ips, elapsed))) => {
                log_debug!(
                    "{} {:?} returned {:?} in {} ms",
                    server.label,
                    mode,
                    ips,
                    elapsed.as_millis()
                );
                for ip in ips {
                    answers.push(Answer {
                        ip,
                        elapsed,
                        server: server.label.clone(),
                    });
                }
            }
            Ok(Err(error)) => {
                // A missing AAAA record is normal on IPv4-only deployments.
                if mode == IpVersion::Ipv6 {
                    log_debug!("DNS {} {:?} unavailable: {error}", server.label, mode);
                } else {
                    log_warn!("DNS {} {:?} failed: {error}", server.label, mode);
                }
            }
            Err(_) => log_warn!("DNS {} worker panicked", server.label),
        }
    }
    answers.sort_by_key(|answer| answer.elapsed);
    answers
}

/// Selects distinct addresses, balancing address families when there is room
/// for both. `answers` is ordered by response latency.
pub fn select_ips(answers: &[Answer], count: usize, allow_non_global: bool) -> Vec<IpAddr> {
    let valid: Vec<&Answer> = answers
        .iter()
        .filter(|answer| {
            let safe = allow_non_global || is_safe_global(&answer.ip);
            if !safe {
                log_warn!(
                    "ignoring non-global address {} from {}",
                    answer.ip,
                    answer.server
                );
            }
            safe
        })
        .collect();

    let mut selected: Vec<IpAddr> = Vec::with_capacity(count);
    if count >= 2 {
        for want_v6 in [false, true] {
            if let Some(answer) = valid
                .iter()
                .find(|answer| answer.ip.is_ipv6() == want_v6 && !selected.contains(&answer.ip))
            {
                selected.push(answer.ip);
                if selected.len() == count {
                    return selected;
                }
            }
        }
    }
    for answer in valid {
        if !selected.contains(&answer.ip) {
            selected.push(answer.ip);
            if selected.len() == count {
                break;
            }
        }
    }
    selected
}

fn is_safe_global(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_global_v4(ip),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => is_global_v4(&v4),
            None => is_global_v6(ip),
        },
    }
}

fn is_global_v4(ip: &Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_private()
        || ip.is_link_local()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // CGNAT 100.64/10
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF protocol assignments
        || (o[0] == 192 && o[1] == 0 && o[2] == 24) // documentation
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) // benchmarking
        || (o[0] == 198 && o[1] == 51 && o[2] == 100) // documentation
        || (o[0] == 203 && o[1] == 0 && o[2] == 113) // documentation
        || o[0] >= 240) // reserved
}

fn is_global_v6(ip: &Ipv6Addr) -> bool {
    let o = ip.octets();
    !(
        ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || (o[0] & 0xfe) == 0xfc // unique local
        || (o[0] == 0xfe && (o[1] & 0xc0) == 0x80) // link-local
        || (o[0] == 0x20 && o[1] == 0x01 && o[2] == 0x0d && o[3] == 0xb8)
        // documentation
    )
}

fn query_server(
    server: &DnsServer,
    hostname: &str,
    ip_version: IpVersion,
    timeout: Duration,
) -> Result<(Vec<IpAddr>, Duration), String> {
    let started = Instant::now();
    let (id, query) = build_query(hostname, ip_version)?;
    let mut response = match server.protocol {
        Protocol::Udp => udp_exchange(server.address, &query, timeout)?,
        Protocol::Tcp => tcp_exchange(server.address, &query, timeout)?,
    };
    let (mut ips, truncated) = parse_response(&query, &response, id)?;
    if truncated {
        if server.protocol != Protocol::Udp {
            return Err("truncated TCP DNS response".into());
        }
        response = tcp_exchange(server.address, &query, timeout)?;
        (ips, _) = parse_response(&query, &response, id)?;
    }
    if ips.is_empty() {
        return Err("response contained no matching addresses".into());
    }
    Ok((ips, started.elapsed()))
}

fn udp_exchange(address: SocketAddr, query: &[u8], timeout: Duration) -> Result<Vec<u8>, String> {
    let socket = UdpSocket::bind(if address.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    })
    .map_err(|e| format!("UDP bind failed: {e}"))?;
    socket
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    socket
        .set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    socket
        .connect(address)
        .map_err(|e| format!("UDP connect failed: {e}"))?;
    socket
        .send(query)
        .map_err(|e| format!("send failed: {e}"))?;
    let mut buffer = vec![0u8; 4096];
    let size = socket
        .recv(&mut buffer)
        .map_err(|e| format!("receive failed: {e}"))?;
    buffer.truncate(size);
    Ok(buffer)
}

fn tcp_exchange(address: SocketAddr, query: &[u8], timeout: Duration) -> Result<Vec<u8>, String> {
    let mut stream = TcpStream::connect_timeout(&address, timeout)
        .map_err(|e| format!("TCP connect failed: {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    let length = u16::try_from(query.len()).map_err(|_| "DNS query too large")?;
    stream
        .write_all(&length.to_be_bytes())
        .and_then(|_| stream.write_all(query))
        .map_err(|e| format!("TCP send failed: {e}"))?;

    let mut length_bytes = [0u8; 2];
    stream
        .read_exact(&mut length_bytes)
        .map_err(|e| format!("TCP length read failed: {e}"))?;
    let length = u16::from_be_bytes(length_bytes) as usize;
    if !(12..=MAX_DNS_MESSAGE).contains(&length) {
        return Err(format!("invalid TCP DNS response length: {length}"));
    }
    let mut buffer = vec![0u8; length];
    stream
        .read_exact(&mut buffer)
        .map_err(|e| format!("TCP response read failed: {e}"))?;
    Ok(buffer)
}

fn build_query(hostname: &str, ip_version: IpVersion) -> Result<(u16, Vec<u8>), String> {
    let id = random_id();
    let mut packet = vec![
        (id >> 8) as u8,
        id as u8,
        0x01,
        0x00, // RD
        0x00,
        0x01, // QDCOUNT
        0x00,
        0x00,
        0x00,
        0x00,
        0x00,
        0x00,
    ];
    for label in hostname.trim_end_matches('.').split('.') {
        let len = u8::try_from(label.len()).map_err(|_| "DNS label too long")?;
        packet.push(len);
        packet.extend_from_slice(label.as_bytes());
    }
    packet.push(0);
    packet.extend_from_slice(&match ip_version {
        IpVersion::Ipv4 | IpVersion::Dual => [0x00, 0x01],
        IpVersion::Ipv6 => [0x00, 0x1c],
    });
    packet.extend_from_slice(&[0x00, 0x01]); // IN
    Ok((id, packet))
}

fn random_id() -> u16 {
    let mut bytes = [0u8; 2];
    if read_os_random(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        bytes = [(nanos >> 8) as u8, nanos as u8];
    }
    u16::from_be_bytes(bytes)
}

#[cfg(windows)]
fn read_os_random(buffer: &mut [u8]) -> std::io::Result<()> {
    unsafe extern "system" {
        fn SystemFunction036(data: *mut core::ffi::c_void, length: u32) -> i32;
    }
    let status = unsafe { SystemFunction036(buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if status == 0 {
        Err(std::io::Error::other("RtlGenRandom failed"))
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn read_os_random(buffer: &mut [u8]) -> std::io::Result<()> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")?.read_exact(buffer)
}

fn parse_response(
    query: &[u8],
    response: &[u8],
    expected_id: u16,
) -> Result<(Vec<IpAddr>, bool), String> {
    if response.len() < 12 {
        return Err("DNS response shorter than header".into());
    }
    let id = u16::from_be_bytes([response[0], response[1]]);
    if id != expected_id {
        return Err("DNS transaction ID mismatch".into());
    }
    if response[2] & 0x80 == 0 {
        return Err("packet is not a DNS response".into());
    }
    if response[2] & 0x02 != 0 {
        return Ok((Vec::new(), true));
    }
    let rcode = response[3] & 0x0f;
    if rcode != 0 {
        return Err(format!("DNS response code {rcode}"));
    }
    let questions = u16::from_be_bytes([response[4], response[5]]);
    let answers = u16::from_be_bytes([response[6], response[7]]);
    if questions != 1 || answers == 0 {
        return Err("DNS response has no answers".into());
    }

    let expected_type = u16::from_be_bytes([query[query.len() - 4], query[query.len() - 3]]);
    let mut query_cursor = 12usize;
    let expected_name = read_name(query, &mut query_cursor)?;
    let mut cursor = 12usize;
    for _ in 0..questions {
        let response_name = read_name(response, &mut cursor)?;
        let qtype = read_u16(response, &mut cursor)?;
        let qclass = read_u16(response, &mut cursor)?;
        if response_name != expected_name || qtype != expected_type || qclass != 1 {
            return Err("DNS question does not match query".into());
        }
    }

    let mut ips = Vec::new();
    for _ in 0..answers {
        skip_name(response, &mut cursor)?;
        let rr_type = read_u16(response, &mut cursor)?;
        let rr_class = read_u16(response, &mut cursor)?;
        let _ttl = read_u32(response, &mut cursor)?;
        let length = read_u16(response, &mut cursor)? as usize;
        let start = cursor;
        let end = start.checked_add(length).ok_or("DNS record overflow")?;
        if end > response.len() {
            return Err("truncated DNS answer record".into());
        }
        let expected_type = u16::from_be_bytes([query[query.len() - 4], query[query.len() - 3]]);
        if rr_class == 1 && rr_type == expected_type && rr_type == 1 && length == 4 {
            ips.push(IpAddr::V4(Ipv4Addr::new(
                response[start],
                response[start + 1],
                response[start + 2],
                response[start + 3],
            )));
        } else if rr_class == 1 && rr_type == expected_type && rr_type == 28 && length == 16 {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&response[start..end]);
            ips.push(IpAddr::V6(Ipv6Addr::from(octets)));
        }
        cursor = end;
    }
    Ok((ips, false))
}

fn read_name(packet: &[u8], cursor: &mut usize) -> Result<String, String> {
    let mut position = *cursor;
    let mut end = None;
    let mut labels = Vec::new();
    let mut visits = 0usize;
    loop {
        visits += 1;
        if visits > 256 {
            return Err("DNS name compression loop".into());
        }
        let length = *packet.get(position).ok_or("truncated DNS name")?;
        match length & 0xc0 {
            0x00 => {
                if length == 0 {
                    if end.is_none() {
                        end = Some(position + 1);
                    }
                    break;
                }
                let start = position + 1;
                let finish = start
                    .checked_add(length as usize)
                    .ok_or("DNS label overflow")?;
                let label = packet.get(start..finish).ok_or("truncated DNS label")?;
                let label =
                    std::str::from_utf8(label).map_err(|_| "DNS label is not ASCII/UTF-8")?;
                labels.push(label.to_ascii_lowercase());
                position = finish;
            }
            0xc0 => {
                let second = *packet.get(position + 1).ok_or("truncated DNS pointer")?;
                let target = (((length as usize) & 0x3f) << 8) | second as usize;
                if target >= packet.len() {
                    return Err("DNS pointer outside packet".into());
                }
                if end.is_none() {
                    end = Some(position + 2);
                }
                position = target;
            }
            _ => return Err("unsupported DNS label type".into()),
        }
    }
    *cursor = end.ok_or("invalid DNS name")?;
    Ok(labels.join("."))
}

fn read_u16(packet: &[u8], cursor: &mut usize) -> Result<u16, String> {
    let end = cursor.checked_add(2).ok_or("DNS cursor overflow")?;
    let bytes = packet.get(*cursor..end).ok_or("truncated DNS field")?;
    *cursor = end;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_u32(packet: &[u8], cursor: &mut usize) -> Result<u32, String> {
    let end = cursor.checked_add(4).ok_or("DNS cursor overflow")?;
    let bytes = packet.get(*cursor..end).ok_or("truncated DNS field")?;
    *cursor = end;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn skip_name(packet: &[u8], cursor: &mut usize) -> Result<(), String> {
    let mut position = *cursor;
    let mut jumped = false;
    let mut visits = 0usize;
    loop {
        visits += 1;
        if visits > 256 {
            return Err("DNS name compression loop".into());
        }
        let length = *packet.get(position).ok_or("truncated DNS name")?;
        match length & 0xc0 {
            0x00 => {
                if length == 0 {
                    if !jumped {
                        *cursor = position + 1;
                    }
                    return Ok(());
                }
                let next = position
                    .checked_add(1 + length as usize)
                    .ok_or("DNS name overflow")?;
                if next > packet.len() {
                    return Err("truncated DNS label".into());
                }
                position = next;
            }
            0xc0 => {
                let second = *packet.get(position + 1).ok_or("truncated DNS pointer")?;
                let target = (((length as usize) & 0x3f) << 8) | second as usize;
                if target >= packet.len() {
                    return Err("DNS pointer outside packet".into());
                }
                if !jumped {
                    *cursor = position + 2;
                    jumped = true;
                }
                position = target;
            }
            _ => return Err("unsupported DNS label type".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_server_forms() {
        assert_eq!(parse_server("1.1.1.1").unwrap().address.port(), 53);
        assert_eq!(
            parse_server("tcp://1.1.1.1").unwrap().protocol,
            Protocol::Tcp
        );
        assert_eq!(
            parse_server("[2606:4700:4700::1111]")
                .unwrap()
                .address
                .port(),
            53
        );
        assert_eq!(
            parse_server("2606:4700:4700::1111").unwrap().address.port(),
            53
        );
        assert!(parse_server("https://1.1.1.1").is_err());
        assert!(parse_server("example.com").is_err());
    }

    #[test]
    fn rejects_bad_hostnames() {
        assert!(validate_hostname("github.com").is_ok());
        assert!(validate_hostname("a.github.com.").is_ok());
        assert!(validate_hostname("bad..example").is_err());
        assert!(validate_hostname("-bad.example").is_err());
        assert!(validate_hostname("1.1.1.1").is_err());
    }

    #[test]
    fn rejects_malformed_and_spoofed_id() {
        let (id, query) = build_query("github.com", IpVersion::Ipv4).unwrap();
        let response = build_test_response(id, &query, &[140, 82, 112, 4]);
        assert_eq!(
            parse_response(&query, &response, id ^ 1),
            Err("DNS transaction ID mismatch".into())
        );
        let mut truncated = response.clone();
        truncated.truncate(20);
        assert!(parse_response(&query, &truncated, id).is_err());
        let mut bad_count = response;
        bad_count[6] = 0xff;
        assert!(parse_response(&query, &bad_count, id).is_err());
    }

    #[test]
    fn rejects_mismatched_question_name() {
        let (id, query) = build_query("github.com", IpVersion::Ipv4).unwrap();
        let mut response = build_test_response(id, &query, &[140, 82, 112, 4]);
        // Replace the first label "github" (6 bytes) with "otherx" of equal length.
        response[13..19].copy_from_slice(b"otherx");
        assert!(parse_response(&query, &response, id).is_err());
    }

    #[test]
    fn parses_a_record_and_compressed_name() {
        let (id, query) = build_query("github.com", IpVersion::Ipv4).unwrap();
        let response = build_test_response(id, &query, &[140, 82, 112, 4]);
        let (ips, _) = parse_response(&query, &response, id).unwrap();
        assert_eq!(ips, vec![IpAddr::V4(Ipv4Addr::new(140, 82, 112, 4))]);
    }

    #[test]
    fn balances_ipv4_and_ipv6_when_two_slots() {
        let answers = vec![
            Answer {
                ip: "140.82.112.4".parse().unwrap(),
                elapsed: Duration::from_millis(2),
                server: "v4-fast".into(),
            },
            Answer {
                ip: "140.82.113.4".parse().unwrap(),
                elapsed: Duration::from_millis(3),
                server: "v4-fast-2".into(),
            },
            Answer {
                ip: "2606:50c0:8000::153".parse().unwrap(),
                elapsed: Duration::from_millis(20),
                server: "v6".into(),
            },
        ];
        assert_eq!(
            select_ips(&answers, 2, false),
            vec![
                "140.82.112.4".parse::<IpAddr>().unwrap(),
                "2606:50c0:8000::153".parse::<IpAddr>().unwrap()
            ]
        );
        assert_eq!(
            select_ips(&answers, 1, false),
            vec!["140.82.112.4".parse::<IpAddr>().unwrap()]
        );
    }

    #[test]
    fn ipv4_only_answers_fill_all_slots() {
        let answers = vec![
            Answer {
                ip: "140.82.112.4".parse().unwrap(),
                elapsed: Duration::from_millis(2),
                server: "a".into(),
            },
            Answer {
                ip: "140.82.113.4".parse().unwrap(),
                elapsed: Duration::from_millis(3),
                server: "b".into(),
            },
        ];
        assert_eq!(select_ips(&answers, 2, false).len(), 2);
    }

    #[test]
    fn selects_fastest_unique_global_addresses() {
        let answers = vec![
            Answer {
                ip: "127.0.0.1".parse().unwrap(),
                elapsed: Duration::from_millis(1),
                server: "bad".into(),
            },
            Answer {
                ip: "140.82.112.4".parse().unwrap(),
                elapsed: Duration::from_millis(2),
                server: "a".into(),
            },
            Answer {
                ip: "140.82.112.4".parse().unwrap(),
                elapsed: Duration::from_millis(3),
                server: "b".into(),
            },
            Answer {
                ip: "140.82.113.4".parse().unwrap(),
                elapsed: Duration::from_millis(4),
                server: "c".into(),
            },
        ];
        assert_eq!(
            select_ips(&answers, 2, false),
            vec![
                IpAddr::V4(Ipv4Addr::new(140, 82, 112, 4)),
                IpAddr::V4(Ipv4Addr::new(140, 82, 113, 4))
            ]
        );
    }

    fn build_test_response(id: u16, query: &[u8], octets: &[u8; 4]) -> Vec<u8> {
        let mut response = vec![
            (id >> 8) as u8,
            id as u8,
            0x81,
            0x80,
            0,
            1,
            0,
            1,
            0,
            0,
            0,
            0,
        ];
        response.extend_from_slice(&query[12..]);
        response.extend_from_slice(&[0xc0, 0x0c, 0x00, 0x01, 0x00, 0x01]);
        response.extend_from_slice(&[0, 0, 0, 60, 0, 4]);
        response.extend_from_slice(octets);
        response
    }
}
