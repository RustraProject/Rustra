//! Closed-loop success throughput for the fixed P00 plaintext exchange only.
use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    net::TcpStream,
    sync::{Arc, Barrier, OnceLock},
    thread,
    time::{Duration, Instant},
};

fn verify(input: &mut impl BufRead, scratch: &mut String) -> io::Result<()> {
    let invalid = || io::Error::other("unexpected plaintext response");
    scratch.clear();
    input.read_line(scratch)?;
    if scratch != "HTTP/1.1 200 OK\r\n" {
        return Err(invalid());
    }
    let mut length = false;
    let mut plain = false;
    for _ in 0..32 {
        scratch.clear();
        if input.read_line(scratch)? == 0 {
            return Err(invalid());
        }
        if scratch == "\r\n" {
            if !length || !plain {
                return Err(invalid());
            }
            let mut payload = [0; 14];
            input.read_exact(&mut payload)?;
            return if &payload == b"Hello, Rustra!" {
                Ok(())
            } else {
                Err(invalid())
            };
        }
        let (key, value) = scratch.split_once(':').ok_or_else(invalid)?;
        if key.eq_ignore_ascii_case("content-length") {
            length = value.trim() == "14"
        }
        if key.eq_ignore_ascii_case("content-type") {
            plain = value.trim() == "text/plain; charset=utf-8"
        }
    }
    Err(invalid())
}

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args().collect();
    let port: u16 = args[1].parse().expect("port");
    let count: usize = args[2].parse().expect("concurrency");
    let seconds: u64 = args[3].parse().expect("seconds");
    assert!((1..=16).contains(&count) && (1..=60).contains(&seconds));
    let ready = Arc::new(Barrier::new(count));
    let epoch = Arc::new(OnceLock::new());
    let mut clients = Vec::new();
    for _ in 0..count {
        let socket = TcpStream::connect(("127.0.0.1", port))?;
        socket.set_nodelay(true)?;
        socket.set_read_timeout(Some(Duration::from_secs(2)))?;
        socket.set_write_timeout(Some(Duration::from_secs(2)))?;
        clients.push(socket);
    }
    let jobs: Vec<_> = clients
        .into_iter()
        .map(|socket| {
            let ready = ready.clone();
            let epoch = epoch.clone();
            thread::spawn(move || {
                let mut client = BufReader::new(socket);
                let mut scratch = String::with_capacity(256);
                ready.wait();
                let start = *epoch.get_or_init(Instant::now) + Duration::from_secs(1);
                let end = start + Duration::from_secs(seconds);
                let mut count = 0_u64;
                while Instant::now() < end {
                    let sent = Instant::now();
                    if client
                        .get_mut()
                        .write_all(b"GET /hello HTTP/1.1\r\nHost: localhost\r\n\r\n")
                        .and_then(|_| verify(&mut client, &mut scratch))
                        .is_err()
                    {
                        return (count, 1_u64);
                    }
                    count += u64::from(sent >= start && Instant::now() <= end);
                }
                (count, 0)
            })
        })
        .collect();
    let (ok, errors) = jobs
        .into_iter()
        .map(|job| job.join().expect("client thread"))
        .fold((0, 0), |(ok, errors), (a, b)| (ok + a, errors + b));
    println!("{ok} {errors}");
    if errors > 0 || ok == 0 {
        return Err(io::Error::other("throughput sample rejected"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_bad_status_length_content_and_truncation() {
        let text = "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 14\r\n\r\nHello, Rustra!";
        let check = |s: &str| verify(&mut s.as_bytes(), &mut String::new()).is_ok();
        assert!(check(text));
        for (from, to) in [
            ("200", "500"),
            ("14", "13"),
            ("Rustra", "Rustrb"),
            ("!", ""),
            ("plain", "html"),
        ] {
            assert!(!check(&text.replace(from, to)));
        }
    }
}
