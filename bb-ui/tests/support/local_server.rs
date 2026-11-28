//! A local HTTP server for a test's page to send requests to, as a mod's JS may (a test
//! runner's collector, a tool on the player's machine). Plain HTTP/1.1, one request per
//! connection, any origin allowed: every request is answered `200 ok`. One with
//! `after=<ms>` in its query is answered that long after it arrived.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct LocalServer {
	pub port: u16,
	requests: Arc<Mutex<Vec<String>>>,
}

impl LocalServer {
	/// Starts serving on a free local port, until the process ends.
	pub fn start() -> Result<LocalServer, String> {
		let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("the local server's port: {e}"))?;
		let port = listener.local_addr().map_err(|e| e.to_string())?.port();
		let requests = Arc::new(Mutex::new(Vec::new()));
		let shared = requests.clone();
		std::thread::spawn(move || {
			for stream in listener.incoming().flatten() {
				let shared = shared.clone();
				std::thread::spawn(move || {
					let _ = serve(stream, &shared);
				});
			}
		});
		Ok(LocalServer { port, requests })
	}

	/// The requests that arrived so far, in order, each as `<method> <target> <body>`.
	pub fn requests(&self) -> Vec<String> {
		self.requests.lock().expect("not poisoned").clone()
	}
}

fn serve(stream: TcpStream, requests: &Mutex<Vec<String>>) -> std::io::Result<()> {
	let mut reader = BufReader::new(stream.try_clone()?);
	let mut request = String::new();
	reader.read_line(&mut request)?;
	let mut length = 0;
	loop {
		let mut header = String::new();
		if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
			break;
		}
		if let Some((name, value)) = header.split_once(':')
			&& name.eq_ignore_ascii_case("content-length")
		{
			length = value.trim().parse().unwrap_or(0);
		}
	}
	let mut body = vec![0; length];
	reader.read_exact(&mut body)?;
	let mut words = request.split_whitespace();
	let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
	requests
		.lock()
		.expect("not poisoned")
		.push(format!("{method} {target} {}", String::from_utf8_lossy(&body)));
	let query = target.split_once('?').map_or("", |(_, query)| query);
	let after = query
		.split('&')
		.find_map(|pair| pair.strip_prefix("after="))
		.and_then(|ms| ms.parse().ok())
		.unwrap_or(0);
	std::thread::sleep(Duration::from_millis(after));
	let (status, answer) = if method == "OPTIONS" { ("204 No Content", "") } else { ("200 OK", "ok") };
	let mut stream = stream;
	write!(
		stream,
		"HTTP/1.1 {status}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
		answer.len()
	)
}
