use chrono::Utc;
use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use crate::JsonCaptureMeta;
use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use uuid::Uuid;

const MAX_HEADER_BYTES: usize = 128 * 1024;
const MAX_CAPTURE_BYTES: usize = 64 * 1024 * 1024;
const MAX_STORE_ITEMS: usize = 12;
const MAX_STORE_TOTAL_BYTES: usize = 96 * 1024 * 1024;

pub struct StoredJsonCapture {
    pub meta: JsonCaptureMeta,
    pub raw_json: String,
}

#[derive(Default)]
pub struct CaptureStore {
    items: VecDeque<StoredJsonCapture>,
    total_bytes: usize,
}

impl CaptureStore {
    pub fn push(&mut self, meta: JsonCaptureMeta, raw_json: String) {
        let len = raw_json.len();
        self.total_bytes += len;
        self.items.push_front(StoredJsonCapture { meta, raw_json });

        while self.items.len() > MAX_STORE_ITEMS
            || (self.items.len() > 2 && self.total_bytes > MAX_STORE_TOTAL_BYTES)
        {
            if let Some(evicted) = self.items.pop_back() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.raw_json.len());
            } else {
                break;
            }
        }
    }

    pub fn list_metas(&self) -> Vec<JsonCaptureMeta> {
        self.items.iter().map(|i| i.meta.clone()).collect()
    }

    pub fn get_raw(&self, id: &str) -> Option<(JsonCaptureMeta, String)> {
        self.items
            .iter()
            .find(|i| i.meta.id == id)
            .map(|i| (i.meta.clone(), i.raw_json.clone()))
    }

    pub fn remove(&mut self, id: &str) {
        if let Some(pos) = self.items.iter().position(|i| i.meta.id == id) {
            if let Some(removed) = self.items.remove(pos) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.raw_json.len());
            }
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.total_bytes = 0;
    }
}

#[derive(Default)]
pub struct ProxyMetrics {
    pub total_requests: AtomicU64,
    pub captured_json: AtomicU64,
    pub last_event: Mutex<String>,
    pub log_path: Mutex<Option<PathBuf>>,
}

impl ProxyMetrics {
    pub fn set_log_path(&self, path: PathBuf) {
        if let Ok(mut g) = self.log_path.lock() {
            *g = Some(path);
        }
    }

    pub fn record(&self, msg: impl Into<String>) {
        let text = msg.into();
        if let Ok(mut g) = self.last_event.lock() {
            *g = text.clone();
        }
        if let Ok(g) = self.log_path.lock() {
            if let Some(path) = g.as_ref() {
                if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
                    let ts = chrono::Local::now().format("%H:%M:%S");
                    let _ = writeln!(f, "[{}] {}", ts, text);
                }
            }
        }
    }

    pub fn snapshot(&self) -> (u64, u64, String) {
        let total = self.total_requests.load(Ordering::Relaxed);
        let cap = self.captured_json.load(Ordering::Relaxed);
        let last = self
            .last_event
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        (total, cap, last)
    }
}

pub struct HttpCaptureProxy {
    port: u16,
    stop: Arc<AtomicBool>,
    metrics: Arc<ProxyMetrics>,
}

impl HttpCaptureProxy {
    pub fn start<F>(
        port: u16,
        log_path: Option<PathBuf>,
        on_capture: F,
    ) -> Result<Self, String>
    where
        F: Fn(JsonCaptureMeta, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("无法监听本地代理端口 127.0.0.1:{} ({})", port, e))?;
        let bound_port = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let metrics = Arc::new(ProxyMetrics::default());
        if let Some(p) = log_path {
            metrics.set_log_path(p);
        }
        metrics.record(format!("代理已启动，监听 127.0.0.1:{}", bound_port));

        let metrics_bg = metrics.clone();
        let cb: Arc<dyn Fn(JsonCaptureMeta, String) + Send + Sync + 'static> = Arc::new(on_capture);

        thread::Builder::new()
            .name("ledge-http-proxy".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if stop_bg.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = incoming else {
                        continue;
                    };
                    let cb_conn = cb.clone();
                    let m_conn = metrics_bg.clone();
                    let _ = thread::Builder::new()
                        .name("ledge-proxy-conn".into())
                        .spawn(move || {
                            if let Err(e) = handle_connection(stream, cb_conn, m_conn.clone()) {
                                m_conn.record(format!("连接处理异常: {}", e));
                            }
                        });
                }
            })
            .map_err(|e| e.to_string())?;

        Ok(Self {
            port: bound_port,
            stop,
            metrics,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn metrics(&self) -> &Arc<ProxyMetrics> {
        &self.metrics
    }

    pub fn stop(&self) {
        if !self.stop.swap(true, Ordering::SeqCst) {
            let _ = TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], self.port)),
                Duration::from_millis(200),
            );
        }
    }
}

impl Drop for HttpCaptureProxy {
    fn drop(&mut self) {
        self.stop();
    }
}

fn handle_connection(
    client: TcpStream,
    on_capture: Arc<dyn Fn(JsonCaptureMeta, String) + Send + Sync + 'static>,
    metrics: Arc<ProxyMetrics>,
) -> std::io::Result<()> {
    let _ = client.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = client.set_write_timeout(Some(Duration::from_secs(60)));
    let _ = client.set_nodelay(true);

    let mut client_writer = client.try_clone()?;
    let mut reader = BufReader::with_capacity(16 * 1024, client);

    let Some(header_bytes) = read_http_header_block(&mut reader)? else {
        return Ok(());
    };
    let (method, target, version, headers) = match parse_request_head(&header_bytes) {
        Some(v) => v,
        None => return Ok(()),
    };

    metrics.total_requests.fetch_add(1, Ordering::Relaxed);

    // 1. CONNECT tunnel: peek first bytes inside tunnel!
    //    - If plain HTTP (e.g. Postman tunneling http://host:8000 inside CONNECT), capture JSON cleanly!
    //    - If TLS (0x16 ClientHello / HTTPS), do pure transparent TCP passthrough (ZERO certificates!).
    if method.eq_ignore_ascii_case("CONNECT") {
        let Some((tunnel_host, tunnel_port)) = split_host_port(&target, 443) else {
            let _ = client_writer.write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 11\r\nConnection: close\r\n\r\nBad Request",
            );
            return Ok(());
        };

        client_writer.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
        client_writer.flush()?;

        // Peek first bytes sent by client inside the established tunnel
        let peeked = reader.fill_buf()?.to_vec();
        if peeked.is_empty() {
            return Ok(());
        }

        if looks_like_plain_http(&peeked) {
            metrics.record(format!("CONNECT 明文 HTTP 隧道: {}:{}", tunnel_host, tunnel_port));
            let Some(inner_hdr) = read_http_header_block(&mut reader)? else {
                return Ok(());
            };
            let Some((m2, t2, v2, h2)) = parse_request_head(&inner_hdr) else {
                return Ok(());
            };
            return forward_http_request(
                &m2,
                &t2,
                &v2,
                &h2,
                Some((tunnel_host, tunnel_port)),
                reader,
                client_writer,
                on_capture,
                metrics,
            );
        }

        // Pure transparent TCP tunnel for HTTPS / binary protocols
        metrics.record(format!("HTTPS 透传: {}:{}", tunnel_host, tunnel_port));
        let host_port = format!("{}:{}", tunnel_host, tunnel_port);
        let upstream = match connect_host_port(&host_port, tunnel_port) {
            Ok(s) => s,
            Err(e) => {
                metrics.record(format!("HTTPS 透传连接失败 {}: {}", host_port, e));
                return Ok(());
            }
        };

        let mut up_write = upstream.try_clone()?;
        let pre = reader.buffer().to_vec();
        if !pre.is_empty() {
            let _ = up_write.write_all(&pre);
            let n = pre.len();
            reader.consume(n);
        }
        let mut client_read = reader.into_inner();
        let mut up_read = upstream;

        let t1 = thread::spawn(move || {
            let _ = std::io::copy(&mut client_read, &mut up_write);
            let _ = up_write.shutdown(Shutdown::Write);
        });
        let _ = std::io::copy(&mut up_read, &mut client_writer);
        let _ = client_writer.shutdown(Shutdown::Write);
        let _ = t1.join();
        return Ok(());
    }

    // 2. Direct push endpoint (optional: POST http://127.0.0.1:27182/ingest/json)
    if target == "/ingest/json" || target.starts_with("/ingest/json?") {
        let req_len = find_header(&headers, "content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        let is_chunked = is_chunked_encoding(&headers);
        let mut body = Vec::new();
        if is_chunked {
            let _ = read_chunked_into(&mut reader, None::<&mut std::io::Sink>, Some(&mut body));
        } else if req_len > 0 {
            let mut limited = reader.take((req_len.min(MAX_CAPTURE_BYTES)) as u64);
            let _ = limited.read_to_end(&mut body);
        }
        let source = find_header(&headers, "x-ledge-source")
            .map(|s| s.to_string())
            .unwrap_or_else(|| "/ingest/json".to_string());
        let encoding = find_header(&headers, "content-encoding").unwrap_or("");
        if let Some(json_text) = decode_and_validate_json(&body, encoding) {
            let size_bytes = json_text.len();
            let host = {
                let from_src = extract_host_display(&source);
                if !from_src.is_empty() {
                    from_src
                } else {
                    "本地直推".to_string()
                }
            };
            let meta = JsonCaptureMeta {
                id: Uuid::new_v4().simple().to_string(),
                method: method.to_uppercase(),
                host,
                url: source.clone(),
                short_path: source.clone(),
                status: 200,
                size_bytes,
                captured_at: Utc::now().timestamp_millis(),
            };
            metrics.captured_json.fetch_add(1, Ordering::Relaxed);
            metrics.record(format!("直推捕获 {} ({} B)", source, size_bytes));
            on_capture(meta, json_text);
        }
        let _ = client_writer.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
        );
        return Ok(());
    }

    // 3. Standard HTTP proxy request (`METHOD http://host[:port]/path HTTP/1.1`)
    forward_http_request(
        &method,
        &target,
        &version,
        &headers,
        None,
        reader,
        client_writer,
        on_capture,
        metrics,
    )
}

#[allow(clippy::too_many_arguments)]
fn forward_http_request(
    method: &str,
    target: &str,
    version: &str,
    headers: &[(String, String)],
    tunnel_default_host: Option<(String, u16)>,
    mut reader: BufReader<TcpStream>,
    mut client_writer: TcpStream,
    on_capture: Arc<dyn Fn(JsonCaptureMeta, String) + Send + Sync + 'static>,
    metrics: Arc<ProxyMetrics>,
) -> std::io::Result<()> {
    let Some((host, port, origin_path, full_url)) =
        parse_http_target(target, headers, tunnel_default_host)
    else {
        metrics.record(format!("无法解析请求目标: {} {}", method, target));
        let _ = client_writer.write_all(
            b"HTTP/1.1 400 Bad Request\r\nContent-Length: 11\r\nConnection: close\r\n\r\nBad Request",
        );
        return Ok(());
    };

    let host_port = format!("{}:{}", host, port);
    let mut upstream = match connect_host_port(&host_port, port) {
        Ok(s) => s,
        Err(e) => {
            metrics.record(format!("上游连接失败 {}: {}", host_port, e));
            let body = format!("Ledge proxy could not reach {}: {}", host_port, e);
            let resp = format!(
                "HTTP/1.1 502 Bad Gateway\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = client_writer.write_all(resp.as_bytes());
            return Ok(());
        }
    };
    let _ = upstream.set_read_timeout(Some(Duration::from_secs(180)));
    let _ = upstream.set_write_timeout(Some(Duration::from_secs(60)));
    let _ = upstream.set_nodelay(true);

    // Build forwarded request headers:
    // - Force Connection: close for clean framing
    // - Rewrite Accept-Encoding -> `gzip, deflate` so upstream won't send undecodable `br`/`zstd`!
    // - Strip `Expect` so upstream won't send an intermediate `100 Continue` frame!
    let mut fwd = String::with_capacity(512);
    fwd.push_str(method);
    fwd.push(' ');
    fwd.push_str(&origin_path);
    fwd.push(' ');
    fwd.push_str(version);
    fwd.push_str("\r\n");

    let mut has_host = false;
    let mut had_accept_enc = false;
    for (k, v) in headers {
        let kl = k.to_ascii_lowercase();
        if kl == "proxy-connection"
            || kl == "proxy-authorization"
            || kl == "connection"
            || kl == "keep-alive"
            || kl == "expect"
        {
            continue;
        }
        if kl == "accept-encoding" {
            had_accept_enc = true;
            fwd.push_str("Accept-Encoding: gzip, deflate\r\n");
            continue;
        }
        if kl == "host" {
            has_host = true;
        }
        fwd.push_str(k);
        fwd.push_str(": ");
        fwd.push_str(v);
        fwd.push_str("\r\n");
    }
    if !has_host {
        if port == 80 {
            fwd.push_str(&format!("Host: {}\r\n", host));
        } else {
            fwd.push_str(&format!("Host: {}:{}\r\n", host, port));
        }
    }
    if !had_accept_enc {
        fwd.push_str("Accept-Encoding: gzip, deflate\r\n");
    }
    fwd.push_str("Connection: close\r\n\r\n");
    upstream.write_all(fwd.as_bytes())?;

    // Stream request body to upstream if present
    let req_chunked = is_chunked_encoding(headers);
    let req_content_len = find_header(headers, "content-length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    if req_chunked {
        read_chunked_into(&mut reader, Some(&mut upstream), None)?;
    } else if req_content_len > 0 {
        copy_exact(&mut reader, &mut upstream, req_content_len)?;
    }
    upstream.flush()?;

    // Read upstream response headers (skip any unexpected 1xx interim status blocks)
    let mut up_reader = BufReader::with_capacity(32 * 1024, upstream);
    let (status_line, status_code, resp_headers) = loop {
        let Some(resp_hdr_bytes) = read_http_header_block(&mut up_reader)? else {
            return Ok(());
        };
        let resp_hdr_text = String::from_utf8_lossy(&resp_hdr_bytes);
        let mut resp_lines = resp_hdr_text.split("\r\n");
        let Some(s_line) = resp_lines.next() else {
            return Ok(());
        };
        let code = s_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(200);
        if (100..200).contains(&code) && code != 101 {
            continue;
        }
        let mut hdrs: Vec<(String, String)> = Vec::new();
        for line in resp_lines {
            if line.is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                hdrs.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        break (s_line.to_string(), code, hdrs);
    };

    // Rewrite response headers with Connection: close and forward immediately to Postman
    let mut out_hdr = String::with_capacity(512);
    out_hdr.push_str(&status_line);
    out_hdr.push_str("\r\n");
    for (k, v) in &resp_headers {
        let kl = k.to_ascii_lowercase();
        if kl == "connection" || kl == "keep-alive" || kl == "proxy-connection" {
            continue;
        }
        out_hdr.push_str(k);
        out_hdr.push_str(": ");
        out_hdr.push_str(v);
        out_hdr.push_str("\r\n");
    }
    out_hdr.push_str("Connection: close\r\n\r\n");
    client_writer.write_all(out_hdr.as_bytes())?;

    let no_body = method.eq_ignore_ascii_case("HEAD") || status_code == 204 || status_code == 304;

    let content_type = find_header(&resp_headers, "content-type")
        .unwrap_or("")
        .to_ascii_lowercase();
    let content_encoding = find_header(&resp_headers, "content-encoding")
        .unwrap_or("")
        .to_ascii_lowercase();
    let resp_chunked = is_chunked_encoding(&resp_headers);
    let resp_len = find_header(&resp_headers, "content-length").and_then(|v| v.parse::<u64>().ok());

    let skip_capture = no_body
        || content_type.starts_with("image/")
        || content_type.starts_with("video/")
        || content_type.starts_with("audio/")
        || content_type.contains("font/");

    let mut captured: Vec<u8> = Vec::new();
    if !no_body {
        if resp_chunked {
            read_chunked_into(
                &mut up_reader,
                Some(&mut client_writer),
                if skip_capture { None } else { Some(&mut captured) },
            )?;
        } else if let Some(len) = resp_len {
            tee_exact(
                &mut up_reader,
                &mut client_writer,
                len,
                if skip_capture { None } else { Some(&mut captured) },
            )?;
        } else {
            tee_to_eof(
                &mut up_reader,
                &mut client_writer,
                if skip_capture { None } else { Some(&mut captured) },
            )?;
        }
    }

    // Finish Postman's socket FIRST so Postman immediately marks the request complete
    let _ = client_writer.flush();
    let _ = client_writer.shutdown(Shutdown::Write);

    let short_path = make_short_path(&origin_path);
    let host_display = format_host_display(&host, port);
    if !skip_capture && !captured.is_empty() && captured.len() <= MAX_CAPTURE_BYTES {
        match decode_and_validate_json(&captured, &content_encoding) {
            Some(json_text) => {
                let size_bytes = json_text.len();
                let meta = JsonCaptureMeta {
                    id: Uuid::new_v4().simple().to_string(),
                    method: method.to_uppercase(),
                    host: host_display.clone(),
                    url: full_url,
                    short_path: short_path.clone(),
                    status: status_code,
                    size_bytes,
                    captured_at: Utc::now().timestamp_millis(),
                };
                metrics.captured_json.fetch_add(1, Ordering::Relaxed);
                metrics.record(format!(
                    "已捕获 JSON: {} {}{} ({}, {} B, enc='{}')",
                    method, host_display, short_path, status_code, size_bytes, content_encoding
                ));
                on_capture(meta, json_text);
            }
            None => {
                metrics.record(format!(
                    "非 JSON 或解码跳过: {} {} ({}, raw={} B, ct='{}', enc='{}')",
                    method,
                    short_path,
                    status_code,
                    captured.len(),
                    content_type,
                    content_encoding
                ));
            }
        }
    } else {
        metrics.record(format!(
            "透传完成: {} {} ({}, raw={} B, skip={})",
            method,
            short_path,
            status_code,
            captured.len(),
            skip_capture
        ));
    }

    Ok(())
}

fn parse_request_head(header_bytes: &[u8]) -> Option<(String, String, String, Vec<(String, String)>)> {
    let header_text = String::from_utf8_lossy(header_bytes);
    let mut lines = header_text.split("\r\n");
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let version = parts.next().unwrap_or("HTTP/1.1").to_string();
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    Some((method, target, version, headers))
}

fn looks_like_plain_http(buf: &[u8]) -> bool {
    const METHODS: &[&[u8]] = &[
        b"GET ",
        b"POST ",
        b"PUT ",
        b"DELETE ",
        b"PATCH ",
        b"HEAD ",
        b"OPTIONS ",
    ];
    METHODS.iter().any(|m| buf.starts_with(m))
}

fn connect_host_port(target: &str, default_port: u16) -> std::io::Result<TcpStream> {
    let addr_str = if target.contains(':') {
        target.to_string()
    } else {
        format!("{}:{}", target, default_port)
    };
    let addrs: Vec<_> = addr_str.to_socket_addrs()?.collect();
    let mut last_err = std::io::Error::new(std::io::ErrorKind::NotFound, "DNS 解析无结果");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(15)) {
            Ok(stream) => return Ok(stream),
            Err(e) => last_err = e,
        }
    }
    Err(last_err)
}

fn read_http_header_block<R: BufRead>(reader: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut buf = Vec::with_capacity(1024);
    loop {
        let mut line = Vec::new();
        let n = reader.read_until(b'\n', &mut line)?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        buf.extend_from_slice(&line);
        if buf.len() > MAX_HEADER_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "HTTP header too large",
            ));
        }
        if line == b"\r\n" || line == b"\n" {
            break;
        }
    }
    Ok(Some(buf))
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn is_chunked_encoding(headers: &[(String, String)]) -> bool {
    find_header(headers, "transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false)
}

fn parse_http_target(
    target: &str,
    headers: &[(String, String)],
    tunnel_default: Option<(String, u16)>,
) -> Option<(String, u16, String, String)> {
    if let Some(rest) = target
        .strip_prefix("http://")
        .or_else(|| target.strip_prefix("HTTP://"))
    {
        let (authority, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        let (host, port) = split_host_port(authority, 80)?;
        return Some((host, port, path.to_string(), target.to_string()));
    }

    let (host, port) = if let Some((h, p)) = tunnel_default {
        (h, p)
    } else {
        let host_hdr = find_header(headers, "host")?;
        split_host_port(host_hdr, 80)?
    };
    let path = if target.starts_with('/') {
        target.to_string()
    } else {
        format!("/{}", target)
    };
    let full = if port == 80 {
        format!("http://{}{}", host, path)
    } else {
        format!("http://{}:{}{}", host, port, path)
    };
    Some((host, port, path, full))
}

fn format_host_display(host: &str, port: u16) -> String {
    let h = host.trim();
    if h.is_empty() {
        return String::new();
    }
    if port == 80 || port == 443 {
        h.to_string()
    } else {
        format!("{}:{}", h, port)
    }
}

pub fn extract_host_display(url: &str) -> String {
    let trimmed = url.trim();
    let rest = if let Some(r) = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("HTTP://"))
    {
        r
    } else if let Some(r) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("HTTPS://"))
    {
        r
    } else {
        return String::new();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("").trim();
    if authority.is_empty() {
        return String::new();
    }
    if let Some((h, p)) = split_host_port(authority, 80) {
        format_host_display(&h, p)
    } else {
        authority.to_string()
    }
}

fn split_host_port(authority: &str, default_port: u16) -> Option<(String, u16)> {
    let trimmed = authority.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((h, p)) = trimmed.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            return Some((h.to_string(), port));
        }
    }
    Some((trimmed.to_string(), default_port))
}

fn make_short_path(origin_path: &str) -> String {
    let no_query = origin_path.split('?').next().unwrap_or(origin_path);
    if no_query.len() <= 42 {
        no_query.to_string()
    } else {
        format!("…{}", &no_query[no_query.len() - 40..])
    }
}

fn copy_exact<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    mut remaining: u64,
) -> std::io::Result<()> {
    let mut buf = [0u8; 32 * 1024];
    while remaining > 0 {
        let to_read = (remaining as usize).min(buf.len());
        let n = reader.read(&mut buf[..to_read])?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    Ok(())
}

fn tee_exact<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    mut remaining: u64,
    mut capture: Option<&mut Vec<u8>>,
) -> std::io::Result<()> {
    let mut buf = [0u8; 32 * 1024];
    while remaining > 0 {
        let to_read = (remaining as usize).min(buf.len());
        let n = reader.read(&mut buf[..to_read])?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        if let Some(cap) = capture.as_deref_mut() {
            if cap.len() + n <= MAX_CAPTURE_BYTES {
                cap.extend_from_slice(&buf[..n]);
            } else {
                cap.clear();
                capture = None;
            }
        }
        remaining -= n as u64;
    }
    Ok(())
}

fn tee_to_eof<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    mut capture: Option<&mut Vec<u8>>,
) -> std::io::Result<()> {
    let mut buf = [0u8; 32 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        if let Some(cap) = capture.as_deref_mut() {
            if cap.len() + n <= MAX_CAPTURE_BYTES {
                cap.extend_from_slice(&buf[..n]);
            } else {
                cap.clear();
                capture = None;
            }
        }
    }
    Ok(())
}

/// Forwards HTTP/1.1 chunked encoding raw bytes verbatim to `writer` while collecting
/// the decoded payload into `capture` (capped at `MAX_CAPTURE_BYTES`).
fn read_chunked_into<R: BufRead, W: Write>(
    reader: &mut R,
    mut writer: Option<&mut W>,
    mut capture: Option<&mut Vec<u8>>,
) -> std::io::Result<()> {
    let mut buf = [0u8; 32 * 1024];
    loop {
        let mut size_line = Vec::new();
        let n = reader.read_until(b'\n', &mut size_line)?;
        if n == 0 {
            break;
        }
        if let Some(w) = writer.as_deref_mut() {
            w.write_all(&size_line)?;
        }
        let line_str = String::from_utf8_lossy(&size_line);
        let hex = line_str.trim().split(';').next().unwrap_or("").trim();
        let Ok(mut chunk_size) = usize::from_str_radix(hex, 16) else {
            break;
        };

        if chunk_size == 0 {
            loop {
                let mut trailer = Vec::new();
                let tn = reader.read_until(b'\n', &mut trailer)?;
                if tn == 0 {
                    break;
                }
                if let Some(w) = writer.as_deref_mut() {
                    w.write_all(&trailer)?;
                }
                if trailer == b"\r\n" || trailer == b"\n" {
                    break;
                }
            }
            break;
        }

        while chunk_size > 0 {
            let to_read = chunk_size.min(buf.len());
            let read_n = reader.read(&mut buf[..to_read])?;
            if read_n == 0 {
                return Ok(());
            }
            if let Some(w) = writer.as_deref_mut() {
                w.write_all(&buf[..read_n])?;
            }
            if let Some(cap) = capture.as_deref_mut() {
                if cap.len() + read_n <= MAX_CAPTURE_BYTES {
                    cap.extend_from_slice(&buf[..read_n]);
                } else {
                    cap.clear();
                    capture = None;
                }
            }
            chunk_size -= read_n;
        }

        let mut crlf = Vec::new();
        let _ = reader.read_until(b'\n', &mut crlf)?;
        if let Some(w) = writer.as_deref_mut() {
            w.write_all(&crlf)?;
        }
    }
    Ok(())
}

fn decode_and_validate_json(raw: &[u8], content_encoding: &str) -> Option<String> {
    let enc = content_encoding.to_ascii_lowercase();
    let decoded_bytes: Vec<u8> = if enc.contains("gzip") || raw.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        let mut dec = GzDecoder::new(raw).take((MAX_CAPTURE_BYTES + 1) as u64);
        dec.read_to_end(&mut out).ok()?;
        if out.len() > MAX_CAPTURE_BYTES {
            return None;
        }
        out
    } else if enc.contains("deflate") {
        let mut out = Vec::new();
        let ok = ZlibDecoder::new(raw)
            .take((MAX_CAPTURE_BYTES + 1) as u64)
            .read_to_end(&mut out)
            .is_ok();
        if !ok {
            out.clear();
            DeflateDecoder::new(raw)
                .take((MAX_CAPTURE_BYTES + 1) as u64)
                .read_to_end(&mut out)
                .ok()?;
        }
        if out.len() > MAX_CAPTURE_BYTES {
            return None;
        }
        out
    } else {
        raw.to_vec()
    };

    let text = match String::from_utf8(decoded_bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    };
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    let looks_json = (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'));
    if !looks_json {
        return None;
    }
    if !crate::validate_json_lenient(trimmed) {
        return None;
    }
    Some(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::sync::mpsc;

    #[test]
    fn proxies_chunked_gzip_json_transparently_and_captures() {
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let up_port = upstream.local_addr().unwrap().port();
        let payload = r#"{"code":0,"data":{"item":"sample","uid":10001}}"#;

        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(payload.as_bytes()).unwrap();
        let gz = enc.finish().unwrap();

        let up_thread = thread::spawn(move || {
            let (mut sock, _) = upstream.accept().unwrap();
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            let hdr = read_http_header_block(&mut reader).unwrap().unwrap();
            let hdr_str = String::from_utf8_lossy(&hdr);
            assert!(hdr_str.starts_with("POST /api/v1/demo/items HTTP/1.1"));
            assert!(hdr_str.contains("Accept-Encoding: gzip, deflate"));
            assert!(!hdr_str.contains("br"));
            let mut req_body = [0u8; 10];
            let _ = reader.read_exact(&mut req_body);

            let resp_hdr = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nTransfer-Encoding: chunked\r\n\r\n";
            sock.write_all(resp_hdr.as_bytes()).unwrap();
            let mid = gz.len() / 2;
            write!(sock, "{:x}\r\n", mid).unwrap();
            sock.write_all(&gz[..mid]).unwrap();
            sock.write_all(b"\r\n").unwrap();
            write!(sock, "{:x}\r\n", gz.len() - mid).unwrap();
            sock.write_all(&gz[mid..]).unwrap();
            sock.write_all(b"\r\n0\r\n\r\n").unwrap();
            sock.flush().unwrap();
            let _ = sock.shutdown(Shutdown::Write);
        });

        let (tx, rx) = mpsc::channel();
        let proxy = HttpCaptureProxy::start(0, None, move |meta, json| {
            let _ = tx.send((meta, json));
        })
        .unwrap();

        let mut client = TcpStream::connect(("127.0.0.1", proxy.port())).unwrap();
        let req = format!(
            "POST http://127.0.0.1:{}/api/v1/demo/items HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept-Encoding: gzip, deflate, br\r\nContent-Type: application/json\r\nContent-Length: 10\r\n\r\n{{\"mode\":2}}",
            up_port, up_port
        );
        client.write_all(req.as_bytes()).unwrap();
        client.flush().unwrap();

        let mut resp_all = Vec::new();
        client.read_to_end(&mut resp_all).unwrap();
        let resp_str = String::from_utf8_lossy(&resp_all);
        assert!(resp_str.starts_with("HTTP/1.1 200 OK"));

        let (meta, captured_json) = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(meta.method, "POST");
        assert_eq!(meta.short_path, "/api/v1/demo/items");
        assert_eq!(meta.status, 200);
        assert_eq!(captured_json, payload);

        up_thread.join().unwrap();
        proxy.stop();
    }

    #[test]
    fn captures_plain_http_tunneled_inside_connect() {
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let up_port = upstream.local_addr().unwrap().port();
        let payload = r#"{"code":0,"tunnel":"ok"}"#;

        let up_thread = thread::spawn(move || {
            let (mut sock, _) = upstream.accept().unwrap();
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            let hdr = read_http_header_block(&mut reader).unwrap().unwrap();
            let hdr_str = String::from_utf8_lossy(&hdr);
            assert!(hdr_str.starts_with("POST /api/v1/demo/items HTTP/1.1"));
            let mut req_body = [0u8; 2];
            let _ = reader.read_exact(&mut req_body);

            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                payload.len(),
                payload
            );
            sock.write_all(resp.as_bytes()).unwrap();
            sock.flush().unwrap();
            let _ = sock.shutdown(Shutdown::Write);
        });

        let (tx, rx) = mpsc::channel();
        let proxy = HttpCaptureProxy::start(0, None, move |meta, json| {
            let _ = tx.send((meta, json));
        })
        .unwrap();

        let mut client = TcpStream::connect(("127.0.0.1", proxy.port())).unwrap();
        write!(
            client,
            "CONNECT 127.0.0.1:{} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
            up_port, up_port
        )
        .unwrap();
        client.flush().unwrap();

        let mut reader = BufReader::new(client.try_clone().unwrap());
        let connect_resp = read_http_header_block(&mut reader).unwrap().unwrap();
        assert!(String::from_utf8_lossy(&connect_resp).contains("200 Connection Established"));

        write!(
            client,
            "POST /api/v1/demo/items HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: 2\r\n\r\n{{}}",
            up_port
        )
        .unwrap();
        client.flush().unwrap();

        let mut body = Vec::new();
        reader.read_to_end(&mut body).unwrap();
        assert!(String::from_utf8_lossy(&body).contains(payload));

        let (meta, captured_json) = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(meta.short_path, "/api/v1/demo/items");
        assert_eq!(meta.host, format!("127.0.0.1:{}", up_port));
        assert_eq!(captured_json, payload);

        up_thread.join().unwrap();
        proxy.stop();
    }

    #[test]
    fn capture_store_removes_single_item_and_extracts_hosts() {
        assert_eq!(extract_host_display("http://api.dev.example.com:80/test"), "api.dev.example.com");
        assert_eq!(extract_host_display("https://prod.example.com:443/v1/list"), "prod.example.com");
        assert_eq!(extract_host_display("http://127.0.0.1:8080/api/v1/demo/items"), "127.0.0.1:8080");
        assert_eq!(extract_host_display("/relative/only"), "");

        let mut store = CaptureStore::default();
        store.push(
            JsonCaptureMeta {
                id: "c1".into(),
                method: "POST".into(),
                host: "api.dev.example.com".into(),
                url: "http://api.dev.example.com/test".into(),
                short_path: "/test".into(),
                status: 200,
                size_bytes: 12,
                captured_at: 1,
            },
            r#"{"env":"dev"}"#.into(),
        );
        store.push(
            JsonCaptureMeta {
                id: "c2".into(),
                method: "POST".into(),
                host: "api.prod.example.com".into(),
                url: "http://api.prod.example.com/test".into(),
                short_path: "/test".into(),
                status: 200,
                size_bytes: 13,
                captured_at: 2,
            },
            r#"{"env":"prod"}"#.into(),
        );
        assert_eq!(store.list_metas().len(), 2);
        store.remove("c1");
        let left = store.list_metas();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, "c2");
        assert_eq!(left[0].host, "api.prod.example.com");
        assert!(store.get_raw("c1").is_none());
        assert!(store.get_raw("c2").is_some());
    }
}

