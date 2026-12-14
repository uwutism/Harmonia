use axum::{
    body::{Body, Bytes},
    http::{HeaderValue, StatusCode},
    response::Response,
};
use futures::Stream;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;
use tokio::sync::mpsc;

const CHUNK: u64 = 256 * 1024;
const STREAM_CHANNEL_CAPACITY: usize = 4;

/// Parse an HTTP `Range: bytes=...` header against a file of `content_length` bytes.
/// `Ok(None)` = no header, `Ok(Some((start, end)))` = satisfiable range, `Err(())` = 416.
pub fn parse_range(range: Option<&str>, content_length: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(raw) = range.map(|s| s.trim()) else {
        return Ok(None);
    };
    let Some(spec) = raw.strip_prefix("bytes=") else {
        return Err(());
    };
    let (start_s, end_s) = spec.split_once('-').ok_or(())?;
    if content_length == 0 {
        return Err(());
    }

    let (start, end) = if start_s.is_empty() {
        if end_s.is_empty() {
            return Err(());
        }
        let suffix: u64 = end_s.parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        let count = suffix.min(content_length);
        (content_length - count, content_length - 1)
    } else {
        let start: u64 = start_s.parse().map_err(|_| ())?;
        let end = if end_s.is_empty() {
            content_length - 1
        } else {
            end_s
                .parse::<u64>()
                .map_err(|_| ())?
                .min(content_length - 1)
        };
        (start, end)
    };

    if start > end || start >= content_length {
        return Err(());
    }
    Ok(Some((start, end)))
}

#[derive(Debug, Clone, Default)]
pub struct StreamOptions {
    pub content_disposition: Option<String>,
    pub etag: Option<String>,
}

pub async fn stream_file(
    path: &Path,
    range: Option<(u64, u64)>,
) -> Result<Response, (StatusCode, String)> {
    stream_file_inner(path, RangeMode::Parsed(range), StreamOptions::default()).await
}

pub async fn stream_file_with_range(
    path: &Path,
    range_header: Option<&str>,
) -> Result<Response, (StatusCode, String)> {
    stream_file_with_options(path, range_header, StreamOptions::default()).await
}

pub async fn stream_file_with_options(
    path: &Path,
    range_header: Option<&str>,
    options: StreamOptions,
) -> Result<Response, (StatusCode, String)> {
    stream_file_inner(
        path,
        RangeMode::Raw(range_header.map(std::string::ToString::to_string)),
        options,
    )
    .await
}

enum RangeMode {
    Parsed(Option<(u64, u64)>),
    Raw(Option<String>),
}

enum PreparedStream {
    RangeNotSatisfiable {
        file_size: u64,
    },
    Inline {
        file_size: u64,
        start: u64,
        end: u64,
        is_partial: bool,
        bytes: Bytes,
    },
    Chunked {
        file_size: u64,
        start: u64,
        end: u64,
        is_partial: bool,
        file: std::fs::File,
    },
}

fn read_exact_or_eof(
    file: &mut std::fs::File,
    buf: &mut Vec<u8>,
    target: usize,
) -> std::io::Result<usize> {
    buf.resize(target, 0);
    let mut read_total = 0;
    while read_total < target {
        match file.read(&mut buf[read_total..target]) {
            Ok(0) => break,
            Ok(n) => read_total += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    buf.truncate(read_total);
    Ok(read_total)
}

fn content_type_for_path(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "flac" => "audio/flac",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "aac" => "audio/aac",
        "m4a" => "audio/mp4",
        "alac" => "audio/mp4",
        "ogg" => "audio/ogg",
        "opus" => "audio/opus",
        "wma" => "audio/x-ms-wma",
        "ape" => "audio/ape",
        "aiff" | "aif" => "audio/x-aiff",
        _ => "application/octet-stream",
    }
}

async fn stream_file_inner(
    path: &Path,
    mode: RangeMode,
    options: StreamOptions,
) -> Result<Response, (StatusCode, String)> {
    let content_type = content_type_for_path(path);
    let path_buf = path.to_path_buf();

    let prepared =
        tokio::task::spawn_blocking(move || -> Result<PreparedStream, (StatusCode, String)> {
            let mut file = std::fs::File::open(&path_buf).map_err(|e| {
                let status = if e.kind() == ErrorKind::NotFound {
                    StatusCode::NOT_FOUND
                } else {
                    StatusCode::INTERNAL_SERVER_ERROR
                };
                (status, e.to_string())
            })?;

            let file_size = file
                .metadata()
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
                .len();

            let range = match mode {
                RangeMode::Parsed(r) => r,
                RangeMode::Raw(raw) => match parse_range(raw.as_deref(), file_size) {
                    Ok(r) => r,
                    Err(()) => return Ok(PreparedStream::RangeNotSatisfiable { file_size }),
                },
            };

            let (start, end, is_partial) = match range {
                Some((s, e)) => {
                    if file_size == 0 || s >= file_size || e >= file_size || s > e {
                        return Ok(PreparedStream::RangeNotSatisfiable { file_size });
                    }
                    (s, e, true)
                }
                None => (0, file_size.saturating_sub(1), false),
            };

            if file_size == 0 {
                return Ok(PreparedStream::Inline {
                    file_size: 0,
                    start: 0,
                    end: 0,
                    is_partial,
                    bytes: Bytes::new(),
                });
            }

            let content_length = end - start + 1;
            if start > 0 {
                file.seek(SeekFrom::Start(start))
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            }

            if content_length <= CHUNK {
                let mut buf = Vec::with_capacity(content_length as usize);
                let n = read_exact_or_eof(&mut file, &mut buf, content_length as usize)
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
                if (n as u64) < content_length {
                    return Err((
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "unexpected EOF while reading requested byte range".into(),
                    ));
                }
                return Ok(PreparedStream::Inline {
                    file_size,
                    start,
                    end,
                    is_partial,
                    bytes: Bytes::from(buf),
                });
            }

            Ok(PreparedStream::Chunked {
                file_size,
                start,
                end,
                is_partial,
                file,
            })
        })
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;

    match prepared {
        PreparedStream::RangeNotSatisfiable { file_size } => {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            response
                .headers_mut()
                .insert("Accept-Ranges", HeaderValue::from_static("bytes"));
            let cr = format!("bytes */{}", file_size);
            if let Ok(hv) = HeaderValue::from_str(&cr) {
                response.headers_mut().insert("Content-Range", hv);
            }
            Ok(response)
        }
        PreparedStream::Inline {
            file_size,
            start,
            end,
            is_partial,
            bytes,
        } => {
            let content_length = bytes.len() as u64;
            build_audio_response(
                Body::from(bytes),
                content_type,
                content_length,
                file_size,
                start,
                end,
                is_partial,
                &options,
            )
        }
        PreparedStream::Chunked {
            file_size,
            start,
            end,
            is_partial,
            file,
        } => {
            let content_length = end - start + 1;
            let body = Body::from_stream(blocking_file_stream(file, content_length));
            build_audio_response(
                body,
                content_type,
                content_length,
                file_size,
                start,
                end,
                is_partial,
                &options,
            )
        }
    }
}

fn build_audio_response(
    body: Body,
    content_type: &str,
    content_length: u64,
    file_size: u64,
    start: u64,
    end: u64,
    is_partial: bool,
    options: &StreamOptions,
) -> Result<Response, (StatusCode, String)> {
    let mut response = Response::new(body);
    *response.status_mut() = if is_partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    response.headers_mut().insert(
        "Content-Type",
        HeaderValue::from_str(content_type)
            .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "bad content type".into()))?,
    );
    response.headers_mut().insert(
        "Content-Length",
        HeaderValue::from_str(&content_length.to_string()).unwrap(),
    );
    response
        .headers_mut()
        .insert("Accept-Ranges", HeaderValue::from_static("bytes"));
    if let Some(cd) = &options.content_disposition {
        if let Ok(hv) = HeaderValue::from_str(cd) {
            response.headers_mut().insert("Content-Disposition", hv);
        }
    }
    if let Some(etag) = &options.etag {
        if let Ok(hv) = HeaderValue::from_str(etag) {
            response.headers_mut().insert("ETag", hv);
        }
    }
    if is_partial {
        let cr = format!("bytes {}-{}/{}", start, end, file_size);
        response
            .headers_mut()
            .insert("Content-Range", HeaderValue::from_str(&cr).unwrap());
    }
    Ok(response)
}

fn blocking_file_stream(
    mut file: std::fs::File,
    len: u64,
) -> impl Stream<Item = std::io::Result<Bytes>> {
    let (tx, rx) = mpsc::channel::<std::io::Result<Bytes>>(STREAM_CHANNEL_CAPACITY);
    tokio::task::spawn_blocking(move || {
        let mut remaining = len;
        while remaining > 0 {
            let target = remaining.min(CHUNK) as usize;
            let mut buf = Vec::with_capacity(target);
            match read_exact_or_eof(&mut file, &mut buf, target) {
                Ok(0) => {
                    let _ = tx.blocking_send(Err(std::io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "unexpected EOF while streaming file",
                    )));
                    break;
                }
                Ok(n) => {
                    remaining -= n as u64;
                    if tx.blocking_send(Ok(Bytes::from(buf))).is_err() {
                        // Receiver dropped (client disconnected/cancelled); exit promptly.
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.blocking_send(Err(e));
                    break;
                }
            }
        }
    });

    futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    })
}
