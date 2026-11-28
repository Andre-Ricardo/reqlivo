use crate::body::{PreparedBody, PreparedRequest};
use crate::error::{Error, ErrorCategory, Result};
use crate::model::CollectionSettings;
use crate::store::EffectiveSettings;
use base64::Engine;
use serde::Serialize;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

pub const MAX_BINARY_PREVIEW: usize = 512 * 1024;
const PROGRESS_BATCH_BYTES: usize = 64 * 1024;
const PROGRESS_BATCH_DELAY: Duration = Duration::from_millis(50);

/// Eventos visuais do envio interativo. A resposta final continua sendo
/// devolvida pela operação original; estes eventos nunca alimentam scripts ou
/// asserções e não exigem estado adicional no servidor interno.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(
    tag = "event",
    content = "data",
    rename_all = "snake_case",
    rename_all_fields = "snake_case"
)]
pub enum ResponseProgressEvent {
    Headers {
        status: u16,
        status_text: String,
        headers: Vec<(String, String)>,
        declared_size: Option<u64>,
        final_url: String,
        requested_url: String,
        content_type: Option<String>,
        redirected: bool,
    },
    Chunk {
        base64: String,
        size_bytes: usize,
        truncated: bool,
    },
}

#[derive(Clone)]
pub struct ResponseProgressSink {
    callback: Arc<dyn Fn(ResponseProgressEvent) + Send + Sync + 'static>,
}

impl ResponseProgressSink {
    pub fn new(callback: impl Fn(ResponseProgressEvent) + Send + Sync + 'static) -> Self {
        Self {
            callback: Arc::new(callback),
        }
    }

    pub fn emit(&self, event: ResponseProgressEvent) {
        (self.callback)(event);
    }
}

struct ChunkEmitter {
    sink: Option<ResponseProgressSink>,
    pending: Vec<u8>,
    deadline: Option<tokio::time::Instant>,
}

impl ChunkEmitter {
    fn new(sink: Option<ResponseProgressSink>) -> Self {
        Self {
            sink,
            pending: Vec::new(),
            deadline: None,
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        if self.sink.is_none() {
            return;
        }
        if self.pending.is_empty() {
            self.deadline = Some(tokio::time::Instant::now() + PROGRESS_BATCH_DELAY);
        }
        self.pending.extend_from_slice(bytes);
    }

    fn should_flush(&self) -> bool {
        self.pending.len() >= PROGRESS_BATCH_BYTES
    }

    fn flush(&mut self, size_bytes: usize, truncated: bool) {
        self.deadline = None;
        let Some(sink) = &self.sink else {
            return;
        };
        if self.pending.is_empty() {
            return;
        }
        let bytes = std::mem::take(&mut self.pending);
        sink.emit(ResponseProgressEvent::Chunk {
            base64: base64::engine::general_purpose::STANDARD.encode(bytes),
            size_bytes,
            truncated,
        });
    }
}

enum NextChunk {
    Cancelled,
    Flush,
    Chunk(std::result::Result<Option<axum::body::Bytes>, reqwest::Error>),
}

async fn next_chunk(
    response: &mut reqwest::Response,
    cancellation: Option<&CancellationToken>,
    flush_deadline: Option<tokio::time::Instant>,
) -> NextChunk {
    match (cancellation, flush_deadline) {
        (Some(token), Some(deadline)) => tokio::select! {
            _ = token.cancelled() => NextChunk::Cancelled,
            _ = tokio::time::sleep_until(deadline) => NextChunk::Flush,
            chunk = response.chunk() => NextChunk::Chunk(chunk),
        },
        (Some(token), None) => tokio::select! {
            _ = token.cancelled() => NextChunk::Cancelled,
            chunk = response.chunk() => NextChunk::Chunk(chunk),
        },
        (None, Some(deadline)) => tokio::select! {
            _ = tokio::time::sleep_until(deadline) => NextChunk::Flush,
            chunk = response.chunk() => NextChunk::Chunk(chunk),
        },
        (None, None) => NextChunk::Chunk(response.chunk().await),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HttpResponse {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub body_text: Option<String>,
    pub body_base64: Option<String>,
    pub is_binary: bool,
    pub truncated: bool,
    pub declared_size: Option<u64>,
    pub size_bytes: usize,
    pub time_ms: u128,
    pub final_url: String,
    pub requested_url: String,
    pub content_type: Option<String>,
    pub redirected: bool,
    #[serde(skip)]
    pub body_bytes: Vec<u8>,
}

pub struct TransportOptions {
    pub settings: EffectiveSettings,
    pub cookie_jar: Arc<reqwest::cookie::Jar>,
    pub cancellation: Option<CancellationToken>,
}

pub async fn send(prepared: PreparedRequest, options: TransportOptions) -> Result<HttpResponse> {
    send_with_progress(prepared, options, None).await
}

fn resolve_path(collection_root: &std::path::Path, raw_path: &str) -> std::path::PathBuf {
    let path = std::path::Path::new(raw_path);
    if path.is_absolute() || collection_root.as_os_str().is_empty() {
        path.to_path_buf()
    } else {
        collection_root.join(path)
    }
}

pub async fn send_with_progress(
    prepared: PreparedRequest,
    options: TransportOptions,
    progress: Option<ResponseProgressSink>,
) -> Result<HttpResponse> {
    if options.settings.offline_only {
        let parsed = url::Url::parse(&prepared.url).map_err(|error| {
            Error::Validation(format!("URL inválida '{}': {error}", prepared.url))
        })?;
        if !is_local_destination(&parsed) {
            return Err(Error::Offline(prepared.display_url.clone()));
        }
    }

    let effective_proxy = prepared
        .resolved_proxy
        .as_ref()
        .or(options.settings.proxy.as_ref());
    let effective_tls = prepared
        .resolved_tls
        .as_ref()
        .or(options.settings.tls.as_ref());

    let redirect_policy = if !options.settings.follow_redirects {
        reqwest::redirect::Policy::none()
    } else if options.settings.offline_only {
        // Redirecionamentos também respeitam o modo offline: um salto para
        // fora da rede local é interrompido e a resposta 3xx é devolvida.
        let max_redirects = options.settings.max_redirects as usize;
        reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= max_redirects || !is_local_destination(attempt.url()) {
                attempt.stop()
            } else {
                attempt.follow()
            }
        })
    } else {
        reqwest::redirect::Policy::limited(options.settings.max_redirects as usize)
    };
    let mut builder = reqwest::Client::builder()
        .cookie_provider(options.cookie_jar.clone())
        .redirect(redirect_policy)
        .pool_max_idle_per_host(2);
    if options.settings.timeout_ms > 0 {
        builder = builder.timeout(Duration::from_millis(options.settings.timeout_ms));
    }

    if let Some(tls) = effective_tls {
        if tls.insecure_skip_verify == Some(true) {
            builder = builder.danger_accept_invalid_certs(true);
        }
        if let Some(ca_path) = tls
            .ca_cert_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            let full_path = resolve_path(&options.settings.collection_root, ca_path);
            let pem_bytes = std::fs::read(&full_path).map_err(|error| Error::Network {
                category: ErrorCategory::Tls,
                message: format!(
                    "não foi possível ler o certificado CA '{}': {error}",
                    full_path.display()
                ),
            })?;
            let certs = reqwest::Certificate::from_pem_bundle(&pem_bytes).map_err(|error| {
                Error::Network {
                    category: ErrorCategory::Tls,
                    message: format!(
                        "certificado CA PEM inválido em '{}': {error}",
                        full_path.display()
                    ),
                }
            })?;
            if certs.is_empty() {
                return Err(Error::Network {
                    category: ErrorCategory::Tls,
                    message: format!(
                        "nenhum certificado CA encontrado em '{}'",
                        full_path.display()
                    ),
                });
            }
            for cert in certs {
                builder = builder.add_root_certificate(cert);
            }
        }
        let cert_path = tls
            .client_cert_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let key_path = tls
            .client_key_path
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        if cert_path.is_none() && key_path.is_some() {
            return Err(Error::Network {
                category: ErrorCategory::Tls,
                message: "chave privada do cliente (client_key_path) configurada sem certificado (client_cert_path)".into(),
            });
        }
        if let Some(cert_path) = cert_path {
            let full_cert = resolve_path(&options.settings.collection_root, cert_path);
            let mut combined_pem = std::fs::read(&full_cert).map_err(|error| Error::Network {
                category: ErrorCategory::Tls,
                message: format!(
                    "não foi possível ler o certificado do cliente '{}': {error}",
                    full_cert.display()
                ),
            })?;
            if let Some(key_path) = key_path {
                let full_key = resolve_path(&options.settings.collection_root, key_path);
                let key_bytes = std::fs::read(&full_key).map_err(|error| Error::Network {
                    category: ErrorCategory::Tls,
                    message: format!(
                        "não foi possível ler a chave privada do cliente '{}': {error}",
                        full_key.display()
                    ),
                })?;
                if !combined_pem.ends_with(b"\n") {
                    combined_pem.push(b'\n');
                }
                combined_pem.extend_from_slice(&key_bytes);
            }
            let identity =
                reqwest::Identity::from_pem(&combined_pem).map_err(|error| Error::Network {
                    category: ErrorCategory::Tls,
                    message: format!(
                        "identidade TLS (certificado/chave privada) inválida em '{}': {error}",
                        full_cert.display()
                    ),
                })?;
            builder = builder.identity(identity);
        }
    }

    if let Some(proxy) = effective_proxy {
        if proxy.disabled {
            builder = builder.no_proxy();
        } else if let Some(proxy_url) = proxy
            .url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
        {
            if options.settings.offline_only {
                let parsed_proxy = url::Url::parse(proxy_url).map_err(|error| Error::Network {
                    category: ErrorCategory::Proxy,
                    message: format!("URL de proxy inválida '{proxy_url}': {error}"),
                })?;
                if !is_local_destination(&parsed_proxy) {
                    return Err(Error::Offline(crate::redact::redact_url(
                        proxy_url,
                        &prepared.secret_values,
                    )));
                }
            }
            let mut req_proxy = reqwest::Proxy::all(proxy_url).map_err(|error| Error::Network {
                category: ErrorCategory::Proxy,
                message: format!("configuração de proxy inválida '{proxy_url}': {error}"),
            })?;
            if let Some(username) = proxy.username.as_deref().filter(|user| !user.is_empty()) {
                req_proxy = req_proxy.basic_auth(username, proxy.password.as_deref().unwrap_or(""));
            }
            if !proxy.no_proxy.is_empty() {
                if let Some(no_proxy) = reqwest::NoProxy::from_string(&proxy.no_proxy.join(",")) {
                    req_proxy = req_proxy.no_proxy(Some(no_proxy));
                }
            }
            builder = builder.proxy(req_proxy);
        }
    }

    let client = builder.build().map_err(|error| {
        Error::Internal(format!("não foi possível criar o cliente HTTP: {error}"))
    })?;

    let method = reqwest::Method::from_bytes(prepared.method.as_bytes()).map_err(|error| {
        Error::Validation(format!(
            "método HTTP inválido '{}': {error}",
            prepared.method
        ))
    })?;
    let mut request = client.request(method, &prepared.url);
    for (name, value) in &prepared.headers {
        let header_name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| Error::Validation(format!("cabeçalho inválido '{name}': {error}")))?;
        let header_value = reqwest::header::HeaderValue::from_str(value).map_err(|error| {
            Error::Validation(format!("valor inválido para o cabeçalho '{name}': {error}"))
        })?;
        request = request.header(header_name, header_value);
    }

    match &prepared.body {
        PreparedBody::None => {}
        PreparedBody::Bytes { bytes, .. } => {
            request = request.body(bytes.clone());
        }
        PreparedBody::Multipart(fields) => {
            let mut form = reqwest::multipart::Form::new();
            for field in fields {
                if let Some(file_name) = &field.file_name {
                    let mut part = reqwest::multipart::Part::bytes(field.value.clone())
                        .file_name(file_name.clone());
                    if let Some(content_type) = &field.content_type {
                        part = part.mime_str(content_type).map_err(|error| {
                            Error::Body(format!("content-type inválido no multipart: {error}"))
                        })?;
                    }
                    form = form.part(field.name.clone(), part);
                } else {
                    form = form.text(
                        field.name.clone(),
                        String::from_utf8_lossy(&field.value).to_string(),
                    );
                }
            }
            request = request.multipart(form);
        }
    }

    let started = Instant::now();
    let response = if let Some(token) = &options.cancellation {
        tokio::select! {
            _ = token.cancelled() => return Err(Error::Cancelled),
            result = request.send() => result,
        }
    } else {
        request.send().await
    }
    .map_err(classify_reqwest_error)?;

    let status = response.status();
    let status_text = status.canonical_reason().unwrap_or("").to_string();
    let raw_final_url = response.url().to_string();
    let redirected = raw_final_url != prepared.url;
    let final_url = crate::redact::redact_url(&raw_final_url, &prepared.secret_values);
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                String::from_utf8_lossy(value.as_bytes()).to_string(),
            )
        })
        .collect();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let declared_size = response
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());

    if let Some(sink) = &progress {
        sink.emit(ResponseProgressEvent::Headers {
            status: status.as_u16(),
            status_text: status_text.clone(),
            headers: headers.clone(),
            declared_size,
            final_url: final_url.clone(),
            requested_url: prepared.display_url.clone(),
            content_type: content_type.clone(),
            redirected,
        });
    }

    let limit = options.settings.max_response_bytes.max(1024);
    let mut body_bytes: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut response = response;
    let mut emitter = ChunkEmitter::new(progress);
    loop {
        match next_chunk(
            &mut response,
            options.cancellation.as_ref(),
            emitter.deadline,
        )
        .await
        {
            NextChunk::Cancelled => return Err(Error::Cancelled),
            NextChunk::Flush => {
                emitter.flush(body_bytes.len(), false);
                continue;
            }
            NextChunk::Chunk(chunk) => {
                let Some(chunk) = chunk.map_err(classify_reqwest_error)? else {
                    emitter.flush(body_bytes.len(), false);
                    break;
                };
                let remaining = limit.saturating_sub(body_bytes.len());
                let accepted = remaining.min(chunk.len());
                body_bytes.extend_from_slice(&chunk[..accepted]);
                emitter.push(&chunk[..accepted]);
                if accepted < chunk.len() {
                    truncated = true;
                    emitter.flush(body_bytes.len(), true);
                    break;
                }
                if emitter.should_flush() {
                    emitter.flush(body_bytes.len(), false);
                }
            }
        }
    }

    let elapsed = started.elapsed();
    let is_text = content_type
        .as_deref()
        .map(is_textual_content_type)
        .unwrap_or_else(|| std::str::from_utf8(&body_bytes).is_ok());
    let (body_text, body_base64) = if is_text {
        (
            Some(
                String::from_utf8_lossy(&body_bytes)
                    .trim_start_matches('\u{feff}')
                    .to_string(),
            ),
            None,
        )
    } else {
        let preview = &body_bytes[..body_bytes.len().min(MAX_BINARY_PREVIEW)];
        (
            None,
            Some(base64::engine::general_purpose::STANDARD.encode(preview)),
        )
    };

    Ok(HttpResponse {
        status: status.as_u16(),
        status_text,
        headers,
        body_text,
        body_base64,
        is_binary: !is_text,
        truncated,
        declared_size,
        size_bytes: body_bytes.len(),
        time_ms: elapsed.as_millis(),
        final_url,
        requested_url: prepared.display_url,
        content_type,
        redirected,
        body_bytes,
    })
}

fn classify_reqwest_error(error: reqwest::Error) -> Error {
    let mut sources = Vec::new();
    let mut source: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(&error);
    while let Some(cause) = source {
        sources.push(cause.to_string().to_lowercase());
        source = cause.source();
    }
    let joined = format!("{error} {}", sources.join(" ")).to_lowercase();

    if error.is_timeout() {
        return Error::Network {
            category: ErrorCategory::Timeout,
            message: "tempo limite esgotado ao conectar ou aguardar a resposta".into(),
        };
    }
    if joined.contains("dns")
        || joined.contains("failed to lookup")
        || joined.contains("name or service not known")
        || joined.contains("nodename nor servname")
    {
        return Error::Network {
            category: ErrorCategory::Dns,
            message: format!("não foi possível resolver o host: {error}"),
        };
    }
    if joined.contains("certificate")
        || joined.contains("tls")
        || joined.contains("ssl")
        || joined.contains("handshake")
    {
        return Error::Network {
            category: ErrorCategory::Tls,
            message: format!("falha de TLS: {error}"),
        };
    }
    if joined.contains("proxy") {
        return Error::Network {
            category: ErrorCategory::Proxy,
            message: format!("falha de proxy: {error}"),
        };
    }
    if error.is_redirect() {
        return Error::Network {
            category: ErrorCategory::Redirect,
            message: format!("redirecionamento excessivo ou inválido: {error}"),
        };
    }
    if error.is_body() || error.is_decode() {
        return Error::Network {
            category: ErrorCategory::Body,
            message: format!("falha ao ler o corpo da resposta: {error}"),
        };
    }
    if error.is_builder() || error.is_request() {
        return Error::Network {
            category: ErrorCategory::Connect,
            message: format!("falha ao enviar a requisição: {error}"),
        };
    }
    Error::Network {
        category: ErrorCategory::Connect,
        message: format!("falha de conexão: {error}"),
    }
}

fn is_textual_content_type(content_type: &str) -> bool {
    let content_type = content_type.to_ascii_lowercase();
    content_type.starts_with("text/")
        || content_type.contains("json")
        || content_type.contains("xml")
        || content_type.contains("javascript")
        || content_type.contains("x-www-form-urlencoded")
        || content_type.contains("graphql")
        || content_type.contains("yaml")
        || content_type.contains("csv")
        || content_type.contains("event-stream")
}

pub fn is_local_destination(url: &url::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(ip) => {
                ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
            }
            IpAddr::V6(ip) => {
                ip.is_loopback()
                    || ip.is_unique_local()
                    || ip.is_unicast_link_local()
                    || ip.is_unspecified()
            }
        };
    }
    false
}

pub fn settings_from_collection(settings: &CollectionSettings) -> EffectiveSettings {
    EffectiveSettings {
        timeout_ms: settings.default_timeout_ms,
        follow_redirects: settings.follow_redirects,
        max_redirects: settings.max_redirects,
        encode_url: true,
        offline_only: settings.offline_only,
        max_response_bytes: settings.max_response_bytes,
        script_timeout_ms: settings.script_timeout_ms,
        proxy: settings.proxy.clone(),
        tls: settings.tls.clone(),
        collection_root: std::path::PathBuf::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_mode_only_allows_local_hosts() {
        assert!(is_local_destination(
            &url::Url::parse("http://127.0.0.1:18080/echo").unwrap()
        ));
        assert!(is_local_destination(
            &url::Url::parse("http://localhost:18080/echo").unwrap()
        ));
        assert!(is_local_destination(
            &url::Url::parse("http://192.168.0.10/echo").unwrap()
        ));
        assert!(!is_local_destination(
            &url::Url::parse("https://example.com/echo").unwrap()
        ));
    }

    #[test]
    fn textual_content_types() {
        assert!(is_textual_content_type("application/json"));
        assert!(is_textual_content_type("text/plain; charset=utf-8"));
        assert!(!is_textual_content_type("image/png"));
    }

    fn dummy_prepared(url: &str) -> PreparedRequest {
        PreparedRequest {
            method: "GET".into(),
            url: url.into(),
            display_url: url.into(),
            headers: vec![],
            display_headers: vec![],
            auth: None,
            body_kind: "none".into(),
            body_preview: None,
            body_size: 0,
            effective_variables: vec![],
            body: PreparedBody::None,
            secret_values: vec![],
            resolved_proxy: None,
            resolved_tls: None,
        }
    }

    #[tokio::test]
    async fn tls_invalid_ca_cert_returns_tls_error() {
        let dir = tempfile::tempdir().unwrap();
        let bad_ca = dir.path().join("bad-ca.pem");
        std::fs::write(&bad_ca, "not a valid pem").unwrap();

        let mut settings = settings_from_collection(&CollectionSettings::default());
        settings.collection_root = dir.path().to_path_buf();
        settings.tls = Some(crate::model::TlsConfig {
            ca_cert_path: Some("bad-ca.pem".into()),
            ..Default::default()
        });

        let options = TransportOptions {
            settings,
            cookie_jar: Arc::new(reqwest::cookie::Jar::default()),
            cancellation: None,
        };
        let err = send(dummy_prepared("http://127.0.0.1:18080/echo"), options)
            .await
            .unwrap_err();
        assert_eq!(err.info().category, ErrorCategory::Tls);
    }

    #[tokio::test]
    async fn tls_invalid_client_identity_returns_tls_error() {
        let dir = tempfile::tempdir().unwrap();
        let bad_cert = dir.path().join("client.pem");
        std::fs::write(&bad_cert, "not a valid client cert").unwrap();

        let mut settings = settings_from_collection(&CollectionSettings::default());
        settings.collection_root = dir.path().to_path_buf();
        settings.tls = Some(crate::model::TlsConfig {
            client_cert_path: Some("client.pem".into()),
            ..Default::default()
        });

        let options = TransportOptions {
            settings,
            cookie_jar: Arc::new(reqwest::cookie::Jar::default()),
            cancellation: None,
        };
        let err = send(dummy_prepared("http://127.0.0.1:18080/echo"), options)
            .await
            .unwrap_err();
        assert_eq!(err.info().category, ErrorCategory::Tls);
    }

    #[tokio::test]
    async fn proxy_blocked_in_offline_mode_when_external() {
        let mut settings = settings_from_collection(&CollectionSettings::default());
        settings.offline_only = true;
        settings.proxy = Some(crate::model::ProxyConfig {
            disabled: false,
            url: Some("http://proxy.example.com:8080".into()),
            username: None,
            password: None,
            no_proxy: vec![],
        });

        let options = TransportOptions {
            settings,
            cookie_jar: Arc::new(reqwest::cookie::Jar::default()),
            cancellation: None,
        };
        let err = send(dummy_prepared("http://127.0.0.1:18080/echo"), options)
            .await
            .unwrap_err();
        assert_eq!(err.info().category, ErrorCategory::Offline);
    }

    #[tokio::test]
    async fn proxy_invalid_url_returns_proxy_error() {
        let mut settings = settings_from_collection(&CollectionSettings::default());
        settings.proxy = Some(crate::model::ProxyConfig {
            disabled: false,
            url: Some("://invalid-proxy".into()),
            username: None,
            password: None,
            no_proxy: vec![],
        });

        let options = TransportOptions {
            settings,
            cookie_jar: Arc::new(reqwest::cookie::Jar::default()),
            cancellation: None,
        };
        let err = send(dummy_prepared("http://127.0.0.1:18080/echo"), options)
            .await
            .unwrap_err();
        assert_eq!(err.info().category, ErrorCategory::Proxy);
    }
}
