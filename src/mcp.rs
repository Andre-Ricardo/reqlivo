//! Servidor Model Context Protocol (MCP) integrado ao Reqlivo via JSON-RPC 2.0 sobre stdio.
//!
//! Permite que agentes de IA e IDEs inspecionem, validem, criem, atualizem e
//! executem coleções OpenCollection local-first sem vazamento de segredos.

use crate::error::{Error, Result};
use crate::model::{Body, Header, Param, RequestFile, Script, SecretProvider};
use crate::redact::{MASK, redact_json, redact_text};
use crate::runner::{self, ExecuteOptions, RunFilters, RunOptions};
use crate::server::AppState;
use crate::store::CollectionStore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i64,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

/// Inicia o servidor MCP lendo mensagens JSON-RPC 2.0 linha a linha de `stdin`
/// e respondendo em `stdout`. Nunca emite logs de diagnóstico em `stdout`.
pub async fn serve_stdio(collection_path: PathBuf) -> Result<()> {
    let root = discover_root(&collection_path);
    let store = CollectionStore::open(&root)?;
    let state = AppState::new(store);

    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut lines = BufReader::new(stdin).lines();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(response) = handle_rpc_message(&state, trimmed).await {
            let mut serialized =
                serde_json::to_string(&response).map_err(|err| Error::Internal(err.to_string()))?;
            serialized.push('\n');
            stdout.write_all(serialized.as_bytes()).await?;
            stdout.flush().await?;
        }
    }

    Ok(())
}

/// Processa uma linha JSON-RPC 2.0 contra o `AppState` em memória.
/// Notificações (mensagens sem `id`) retornam `None`.
pub async fn handle_rpc_message(state: &AppState, line: &str) -> Option<Value> {
    let parsed: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(error) => {
            return Some(rpc_error_response(
                Value::Null,
                -32700,
                format!("JSON inválido: {error}"),
                None,
            ));
        }
    };

    let req: JsonRpcRequest = match serde_json::from_value(parsed) {
        Ok(req) => req,
        Err(error) => {
            return Some(rpc_error_response(
                Value::Null,
                -32600,
                format!("Requisição JSON-RPC inválida: {error}"),
                None,
            ));
        }
    };

    // Notificações JSON-RPC não possuem `id` e não geram resposta.
    let id = req.id?;

    match dispatch_method(state, &req.method, &req.params).await {
        Ok(result) => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        })),
        Err(err) => Some(rpc_error_response(id, err.code, err.message, err.data)),
    }
}

fn rpc_error_response(id: Value, code: i64, message: String, data: Option<Value>) -> Value {
    let error = JsonRpcError {
        code,
        message,
        data,
    };
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": error,
    })
}

async fn dispatch_method(
    state: &AppState,
    method: &str,
    params: &Value,
) -> std::result::Result<Value, JsonRpcError> {
    match method {
        "initialize" => Ok(handle_initialize(params)),
        "ping" => Ok(json!({})),
        "resources/list" => Ok(handle_resources_list()),
        "resources/read" => handle_resources_read(state, params).await,
        "prompts/list" => Ok(handle_prompts_list()),
        "prompts/get" => handle_prompts_get(state, params).await,
        "tools/list" => Ok(handle_tools_list()),
        "tools/call" => handle_tools_call(state, params).await,
        other if other.starts_with("notifications/") => Ok(json!({})),
        other => Err(JsonRpcError {
            code: -32601,
            message: format!("Método MCP não encontrado: '{other}'"),
            data: None,
        }),
    }
}

fn handle_initialize(params: &Value) -> Value {
    let protocol_version = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .filter(|version| !version.trim().is_empty())
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);

    json!({
        "protocolVersion": protocol_version,
        "capabilities": {
            "tools": { "listChanged": false },
            "resources": { "subscribe": false, "listChanged": false },
            "prompts": { "listChanged": false }
        },
        "serverInfo": {
            "name": "reqlivo-mcp",
            "version": crate::VERSION
        }
    })
}

// ---------------------------------------------------------------------------
// Resources
// ---------------------------------------------------------------------------

fn handle_resources_list() -> Value {
    json!({
        "resources": [
            {
                "uri": "reqlivo://collection/manifest",
                "name": "Manifesto da Coleção",
                "description": "Resumo seguro do manifesto OpenCollection e configurações",
                "mimeType": "application/json"
            },
            {
                "uri": "reqlivo://collection/tree",
                "name": "Árvore da Coleção",
                "description": "Árvore de pastas e requisições da coleção em ordem de execução",
                "mimeType": "application/json"
            },
            {
                "uri": "reqlivo://collection/environments",
                "name": "Ambientes da Coleção",
                "description": "Ambientes disponíveis com valores secretos mascarados",
                "mimeType": "application/json"
            },
            {
                "uri": "reqlivo://collection/history",
                "name": "Histórico de Execuções",
                "description": "Histórico recente de execuções locais da coleção",
                "mimeType": "application/json"
            }
        ]
    })
}

async fn handle_resources_read(
    state: &AppState,
    params: &Value,
) -> std::result::Result<Value, JsonRpcError> {
    let uri = params
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| JsonRpcError {
            code: -32602,
            message: "Parâmetro 'uri' é obrigatório em resources/read".into(),
            data: None,
        })?;

    let payload = match uri {
        "reqlivo://collection/manifest" => {
            let store = state.store.read().await;
            let secrets = known_secret_values(&store);
            let mut val = json!({
                "name": store.manifest.info.name,
                "summary": store.manifest.info.summary,
                "version": store.manifest.info.version,
                "opencollection": store.manifest.opencollection,
                "root": store.root,
                "generation": store.generation,
                "manifestRevision": store.manifest_revision,
                "defaultEnvironment": store.default_environment(),
                "offline": offline_active(&store),
                "settings": store.manifest.settings(),
                "environments": store.manifest.environments().iter().map(|env| &env.name).collect::<Vec<_>>(),
            });
            redact_json(&mut val, &secrets);
            val
        }
        "reqlivo://collection/tree" => {
            let store = state.store.read().await;
            let secrets = known_secret_values(&store);
            let mut val = json!({
                "collection": store.manifest.info.name,
                "generation": store.generation,
                "tree": store.tree(),
            });
            redact_json(&mut val, &secrets);
            val
        }
        "reqlivo://collection/environments" => {
            let store = state.store.read().await;
            build_environments_view(&store)
        }
        "reqlivo://collection/history" => {
            let store = state.store.read().await;
            let secrets = known_secret_values(&store);
            let mut val = json!({
                "runs": state.log.read_history(20),
            });
            redact_json(&mut val, &secrets);
            val
        }
        other => {
            return Err(JsonRpcError {
                code: -32602,
                message: format!("Recurso não encontrado: '{other}'"),
                data: None,
            });
        }
    };

    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into());
    Ok(json!({
        "contents": [
            {
                "uri": uri,
                "mimeType": "application/json",
                "text": text
            }
        ]
    }))
}

// ---------------------------------------------------------------------------
// Prompts
// ---------------------------------------------------------------------------

fn handle_prompts_list() -> Value {
    json!({
        "prompts": [
            {
                "name": "inspect_collection",
                "description": "Gera um resumo estruturado da coleção, ambientes e problemas de validação",
                "arguments": []
            },
            {
                "name": "debug_request",
                "description": "Monta o contexto completo (redigido) de uma requisição para diagnóstico",
                "arguments": [
                    {
                        "name": "request_id",
                        "description": "ID da requisição a inspecionar",
                        "required": true
                    }
                ]
            }
        ]
    })
}

async fn handle_prompts_get(
    state: &AppState,
    params: &Value,
) -> std::result::Result<Value, JsonRpcError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| JsonRpcError {
            code: -32602,
            message: "Parâmetro 'name' é obrigatório em prompts/get".into(),
            data: None,
        })?;
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    match name {
        "inspect_collection" => {
            let store = state.store.read().await;
            let info = build_collection_info(&store);
            let text = format!(
                "Analise a seguinte coleção Reqlivo (OpenCollection) e aponte melhorias ou problemas de validação:\n\n{}",
                serde_json::to_string_pretty(&info).unwrap_or_default()
            );
            Ok(json!({
                "description": "Resumo e validação da coleção",
                "messages": [
                    {
                        "role": "user",
                        "content": {
                            "type": "text",
                            "text": text
                        }
                    }
                ]
            }))
        }
        "debug_request" => {
            let request_id = arguments
                .get("request_id")
                .and_then(Value::as_str)
                .ok_or_else(|| JsonRpcError {
                    code: -32602,
                    message: "Argumento 'request_id' é obrigatório para debug_request".into(),
                    data: None,
                })?;
            let store = state.store.read().await;
            let detail =
                build_redacted_request_detail(&store, request_id).map_err(|err| JsonRpcError {
                    code: -32602,
                    message: err.to_string(),
                    data: None,
                })?;
            let text = format!(
                "Diagnostique a requisição abaixo da coleção '{}' (segredos mascarados):\n\n{}",
                store.manifest.info.name,
                serde_json::to_string_pretty(&detail).unwrap_or_default()
            );
            Ok(json!({
                "description": format!("Contexto de diagnóstico da requisição {request_id}"),
                "messages": [
                    {
                        "role": "user",
                        "content": {
                            "type": "text",
                            "text": text
                        }
                    }
                ]
            }))
        }
        other => Err(JsonRpcError {
            code: -32602,
            message: format!("Prompt desconhecido: '{other}'"),
            data: None,
        }),
    }
}

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

fn handle_tools_list() -> Value {
    json!({
        "tools": [
            {
                "name": "collection_info",
                "description": "Retorna informações da coleção, contagem de pastas/requisições, ambientes, status offline e validação.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            },
            {
                "name": "list_requests",
                "description": "Lista todas as requisições em ordem de execução, com filtro opcional por tag ou folder_id.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "tag": {
                            "type": "string",
                            "description": "Filtra requisições que possuem esta tag (própria ou herdada da pasta)"
                        },
                        "folder_id": {
                            "type": "string",
                            "description": "Filtra requisições contidas nesta pasta (ou subpastas)"
                        }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "get_request",
                "description": "Obtém detalhes completos de uma requisição por request_id (redigindo segredos conhecidos).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "request_id": {
                            "type": "string",
                            "description": "ID da requisição (ex.: req_...)"
                        }
                    },
                    "required": ["request_id"],
                    "additionalProperties": false
                }
            },
            {
                "name": "create_request",
                "description": "Cria uma nova requisição HTTP na coleção.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "Nome da requisição"
                        },
                        "method": {
                            "type": "string",
                            "description": "Método HTTP (GET, POST, PUT, DELETE, PATCH, etc.)"
                        },
                        "url": {
                            "type": "string",
                            "description": "URL da requisição (pode conter templates {{var}})"
                        },
                        "parent_id": {
                            "type": "string",
                            "description": "ID opcional da pasta pai"
                        },
                        "headers": {
                            "type": "array",
                            "description": "Cabeçalhos HTTP opcionais",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "name": { "type": "string" },
                                    "value": { "type": "string" },
                                    "disabled": { "type": "boolean" }
                                },
                                "required": ["name", "value"]
                            }
                        },
                        "body": {
                            "type": "object",
                            "description": "Corpo opcional da requisição (ex.: { \"type\": \"json\", \"data\": \"{...}\" })"
                        }
                    },
                    "required": ["name", "method", "url"],
                    "additionalProperties": false
                }
            },
            {
                "name": "update_request",
                "description": "Atualiza método, URL, nome, headers, params, body ou scripts de uma requisição existente.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "request_id": {
                            "type": "string",
                            "description": "ID da requisição a atualizar"
                        },
                        "name": { "type": "string" },
                        "method": { "type": "string" },
                        "url": { "type": "string" },
                        "headers": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "name": { "type": "string" },
                                    "value": { "type": "string" },
                                    "disabled": { "type": "boolean" }
                                },
                                "required": ["name", "value"]
                            }
                        },
                        "params": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "name": { "type": "string" },
                                    "value": { "type": "string" },
                                    "type": { "type": "string", "enum": ["query", "path"] },
                                    "disabled": { "type": "boolean" }
                                },
                                "required": ["name", "value"]
                            }
                        },
                        "body": {
                            "type": ["object", "null"],
                            "description": "Corpo da requisição ou null para remover"
                        },
                        "scripts": {
                            "type": "array",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "type": {
                                        "type": "string",
                                        "enum": ["before-request", "after-response", "tests", "hooks"]
                                    },
                                    "code": { "type": "string" }
                                },
                                "required": ["type", "code"]
                            }
                        }
                    },
                    "required": ["request_id"],
                    "additionalProperties": false
                }
            },
            {
                "name": "delete_request",
                "description": "Move uma requisição para a lixeira recuperável (.reqlivo/trash).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "request_id": {
                            "type": "string",
                            "description": "ID da requisição a excluir"
                        }
                    },
                    "required": ["request_id"],
                    "additionalProperties": false
                }
            },
            {
                "name": "send_request",
                "description": "Executa uma requisição e retorna status HTTP, tempo, headers redigidos, prévia do corpo redigida, resultados de testes e logs.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "request_id": {
                            "type": "string",
                            "description": "ID da requisição a enviar"
                        },
                        "environment": {
                            "type": "string",
                            "description": "Nome opcional do ambiente (usa o ambiente padrão se omitido)"
                        }
                    },
                    "required": ["request_id"],
                    "additionalProperties": false
                }
            },
            {
                "name": "run_collection",
                "description": "Executa a coleção ou subconjunto filtrado e grava o relatório no histórico local.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "environment": {
                            "type": "string",
                            "description": "Nome opcional do ambiente"
                        },
                        "tags": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Filtro opcional de tags"
                        },
                        "request_ids": {
                            "type": "array",
                            "items": { "type": "string" },
                            "description": "Filtro opcional de IDs de requisições"
                        },
                        "folder_id": {
                            "type": "string",
                            "description": "Filtro opcional por ID de pasta"
                        }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "list_environments",
                "description": "Lista ambientes e variáveis, nunca revelando o valor de variáveis secretas (apenas indicando disponibilidade da referência).",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            },
            {
                "name": "validate_collection",
                "description": "Executa a validação estrutural da coleção e retorna valid, issues, warnings e unsupported.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        ]
    })
}

async fn handle_tools_call(
    state: &AppState,
    params: &Value,
) -> std::result::Result<Value, JsonRpcError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| JsonRpcError {
            code: -32602,
            message: "Parâmetro 'name' é obrigatório em tools/call".into(),
            data: None,
        })?;
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    match execute_tool(state, name, &arguments).await {
        Ok(value) => {
            let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".into());
            Ok(json!({
                "content": [
                    {
                        "type": "text",
                        "text": text
                    }
                ],
                "isError": false
            }))
        }
        Err(error) => {
            let store = state.store.read().await;
            let secrets = known_secret_values(&store);
            let mut info = serde_json::to_value(error.info()).unwrap_or_else(|_| {
                json!({
                    "message": error.to_string()
                })
            });
            redact_json(&mut info, &secrets);
            let text = serde_json::to_string_pretty(&info).unwrap_or_else(|_| error.to_string());
            Ok(json!({
                "content": [
                    {
                        "type": "text",
                        "text": text
                    }
                ],
                "isError": true
            }))
        }
    }
}

async fn execute_tool(state: &AppState, name: &str, args: &Value) -> Result<Value> {
    match name {
        "collection_info" => {
            let store = state.store.read().await;
            Ok(build_collection_info(&store))
        }
        "list_requests" => {
            let store = state.store.read().await;
            let tag_filter = args
                .get("tag")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let folder_filter = args
                .get("folder_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let secrets = known_secret_values(&store);

            let mut list = Vec::new();
            for req in store.all_requests_in_order() {
                let effective_tags = store.request_tags(&req.id).unwrap_or_default();
                if let Some(tag) = tag_filter {
                    if !effective_tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                        continue;
                    }
                }
                if let Some(folder_id) = folder_filter {
                    if !store.is_in_folder(&req.id, folder_id) {
                        continue;
                    }
                }
                list.push(json!({
                    "id": req.id,
                    "name": redact_text(&req.name, &secrets),
                    "method": req.file.http.method,
                    "url": redact_text(&req.file.http.url, &secrets),
                    "path": req.rel_path,
                    "parentId": req.parent,
                    "seq": req.seq,
                    "tags": effective_tags,
                }));
            }
            Ok(json!({
                "total": list.len(),
                "requests": list,
            }))
        }
        "get_request" => {
            let request_id = required_str(args, "request_id")?;
            let store = state.store.read().await;
            build_redacted_request_detail(&store, request_id)
        }
        "create_request" => {
            let name = required_str(args, "name")?.to_string();
            let method = required_str(args, "method")?.to_string();
            let url = required_str(args, "url")?.to_string();
            let parent_id = args
                .get("parent_id")
                .and_then(Value::as_str)
                .map(str::to_string);

            let headers: Option<Vec<Header>> = match args.get("headers") {
                Some(val) if !val.is_null() => Some(
                    serde_json::from_value(val.clone())
                        .map_err(|err| Error::Validation(format!("headers inválidos: {err}")))?,
                ),
                _ => None,
            };
            let body: Option<Body> = match args.get("body") {
                Some(val) if !val.is_null() => Some(
                    serde_json::from_value(val.clone())
                        .map_err(|err| Error::Validation(format!("body inválido: {err}")))?,
                ),
                _ => None,
            };

            let mut store = state.store.write().await;
            let mut payload = store.create_request(parent_id.as_deref(), name, method, url)?;

            if headers.is_some() || body.is_some() {
                let mut req_file = payload.request.clone();
                if let Some(h) = headers {
                    req_file.http.headers = h;
                }
                if let Some(b) = body {
                    req_file.http.body = Some(b);
                }
                payload = store.save_request(&payload.id, req_file, Some(&payload.revision))?;
            }

            state.log.event(
                "info",
                "mcp.request.create",
                "requisição criada via MCP",
                json!({ "requestId": payload.id, "path": payload.path }),
                &[],
            );

            let secrets = known_secret_values(&store);
            let mut out =
                serde_json::to_value(&payload).map_err(|err| Error::Internal(err.to_string()))?;
            redact_json(&mut out, &secrets);
            Ok(out)
        }
        "update_request" => {
            let request_id = required_str(args, "request_id")?;
            let mut store = state.store.write().await;
            let entry = store.request(request_id)?.clone();
            let mut req_file: RequestFile = entry.file.clone();

            if let Some(name) = args.get("name").and_then(Value::as_str) {
                req_file.info.name = name.to_string();
            }
            if let Some(method) = args.get("method").and_then(Value::as_str) {
                req_file.http.method = method.to_string();
            }
            if let Some(url) = args.get("url").and_then(Value::as_str) {
                req_file.http.url = url.to_string();
            }
            if let Some(headers_val) = args.get("headers") {
                if !headers_val.is_null() {
                    let headers: Vec<Header> = serde_json::from_value(headers_val.clone())
                        .map_err(|err| Error::Validation(format!("headers inválidos: {err}")))?;
                    req_file.http.headers = headers;
                }
            }
            if let Some(params_val) = args.get("params") {
                if !params_val.is_null() {
                    let params: Vec<Param> = serde_json::from_value(params_val.clone())
                        .map_err(|err| Error::Validation(format!("params inválidos: {err}")))?;
                    req_file.http.params = params;
                }
            }
            if let Some(body_val) = args.get("body") {
                if body_val.is_null() {
                    req_file.http.body = None;
                } else {
                    let body: Body = serde_json::from_value(body_val.clone())
                        .map_err(|err| Error::Validation(format!("body inválido: {err}")))?;
                    req_file.http.body = Some(body);
                }
            }
            if let Some(scripts_val) = args.get("scripts") {
                if !scripts_val.is_null() {
                    let scripts: Vec<Script> = serde_json::from_value(scripts_val.clone())
                        .map_err(|err| Error::Validation(format!("scripts inválidos: {err}")))?;
                    req_file.runtime.scripts = scripts;
                }
            }

            let payload = store.save_request(request_id, req_file, Some(&entry.revision))?;
            state.log.event(
                "info",
                "mcp.request.update",
                "requisição atualizada via MCP",
                json!({ "requestId": payload.id, "path": payload.path }),
                &[],
            );

            let secrets = known_secret_values(&store);
            let mut out =
                serde_json::to_value(&payload).map_err(|err| Error::Internal(err.to_string()))?;
            redact_json(&mut out, &secrets);
            Ok(out)
        }
        "delete_request" => {
            let request_id = required_str(args, "request_id")?;
            let mut store = state.store.write().await;
            let trash_id = store.delete_request(request_id)?;
            state.log.event(
                "info",
                "mcp.request.delete",
                "requisição movida para a lixeira via MCP",
                json!({ "requestId": request_id, "trash": trash_id }),
                &[],
            );
            Ok(json!({
                "requestId": request_id,
                "trashId": trash_id,
                "deleted": true,
            }))
        }
        "send_request" => {
            let request_id = required_str(args, "request_id")?.to_string();
            let environment = args
                .get("environment")
                .and_then(Value::as_str)
                .map(str::to_string);

            let (store_clone, request_file, secrets) = {
                let store = state.store.read().await;
                let req = store.request(&request_id)?.file.clone();
                req.validate()?;
                let secrets = known_secret_values(&store);
                (store.clone(), req, secrets)
            };

            let outcome = runner::execute_single(
                &store_clone,
                &request_id,
                &request_file,
                ExecuteOptions {
                    environment: environment.clone(),
                    cookie_jar: state.cookie_jar.clone(),
                    cancellation: None,
                },
            )
            .await?;

            state.log.event(
                "info",
                "mcp.request.send",
                "requisição enviada via MCP",
                json!({
                    "requestId": request_id,
                    "environment": environment,
                    "status": outcome.run.status,
                    "httpStatus": outcome.run.http_status,
                    "durationMs": outcome.run.duration_ms,
                }),
                &secrets,
            );

            let mut out = json!({
                "requestId": outcome.run.request_id,
                "name": outcome.run.name,
                "method": outcome.run.method,
                "url": outcome.run.url,
                "status": outcome.run.status,
                "httpStatus": outcome.run.http_status,
                "durationMs": outcome.run.duration_ms,
                "response": outcome.run.response,
                "tests": outcome.run.tests,
                "logs": outcome.run.logs,
                "error": outcome.run.error,
                "auth": outcome.run.auth,
                "effectiveVariables": outcome.run.effective_variables,
            });
            redact_json(&mut out, &secrets);
            Ok(out)
        }
        "run_collection" => {
            let environment = args
                .get("environment")
                .and_then(Value::as_str)
                .map(str::to_string);
            let tags: Vec<String> = args
                .get("tags")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let request_ids: Vec<String> = args
                .get("request_ids")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let folder_id = args
                .get("folder_id")
                .and_then(Value::as_str)
                .map(str::to_string);

            let (store_clone, secrets) = {
                let store = state.store.read().await;
                (store.clone(), known_secret_values(&store))
            };

            let report = runner::run_collection(
                &store_clone,
                RunOptions {
                    environment,
                    filters: RunFilters {
                        tags,
                        request_ids,
                        folder_id,
                    },
                    cookie_jar: state.cookie_jar.clone(),
                    cancellation: None,
                },
                BTreeMap::new(),
            )
            .await?;

            state.log.history(&report);
            state.log.event(
                "info",
                "mcp.collection.run",
                "coleção executada via MCP",
                json!({
                    "runId": report.id,
                    "summary": report.summary,
                    "deterministicHash": report.deterministic_hash,
                }),
                &secrets,
            );

            let mut out =
                serde_json::to_value(&report).map_err(|err| Error::Internal(err.to_string()))?;
            redact_json(&mut out, &secrets);
            Ok(out)
        }
        "list_environments" => {
            let store = state.store.read().await;
            Ok(build_environments_view(&store))
        }
        "validate_collection" => {
            let store = state.store.read().await;
            let issues = store.validate();
            Ok(json!({
                "valid": issues.is_empty() && store.unsupported.is_empty(),
                "issues": issues,
                "warnings": store.warnings,
                "unsupported": store.unsupported,
            }))
        }
        other => Err(Error::Validation(format!(
            "ferramenta MCP desconhecida: '{other}'"
        ))),
    }
}

fn required_str<'a>(args: &'a Value, field: &str) -> Result<&'a str> {
    args.get(field)
        .and_then(Value::as_str)
        .filter(|val| !val.trim().is_empty())
        .ok_or_else(|| Error::Validation(format!("o argumento '{field}' é obrigatório")))
}

fn offline_active(store: &CollectionStore) -> bool {
    store.manifest.settings().offline_only
        || std::env::var("REQLIVO_OFFLINE")
            .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
}

/// Coleta todos os valores de segredos conhecidos no ambiente do processo que
/// são referenciados pela coleção ou pelas requisições, para garantir redaction
/// mesmo fora do runner.
fn known_secret_values(store: &CollectionStore) -> Vec<String> {
    let mut secrets = Vec::new();
    for reference in store.manifest.secret_refs() {
        if reference.provider == SecretProvider::Env {
            if let Ok(value) = std::env::var(&reference.key) {
                if value.len() >= 4 {
                    secrets.push(value);
                }
            }
        }
    }
    for req in store.requests.values() {
        for reference in req.file.secret_refs() {
            if reference.provider == SecretProvider::Env {
                if let Ok(value) = std::env::var(&reference.key) {
                    if value.len() >= 4 {
                        secrets.push(value);
                    }
                }
            }
        }
    }
    secrets
}

fn build_collection_info(store: &CollectionStore) -> Value {
    let issues = store.validate();
    let environments: Vec<String> = store
        .manifest
        .environments()
        .iter()
        .map(|env| env.name.clone())
        .collect();
    json!({
        "name": store.manifest.info.name,
        "summary": store.manifest.info.summary,
        "version": store.manifest.info.version,
        "opencollection": store.manifest.opencollection,
        "root": store.root,
        "generation": store.generation,
        "manifestRevision": store.manifest_revision,
        "foldersCount": store.folders.len(),
        "requestsCount": store.requests.len(),
        "environments": environments,
        "defaultEnvironment": store.default_environment(),
        "offline": offline_active(store),
        "valid": issues.is_empty() && store.unsupported.is_empty(),
        "issues": issues,
        "warnings": store.warnings,
        "unsupported": store.unsupported,
    })
}

fn build_environments_view(store: &CollectionStore) -> Value {
    let secrets = known_secret_values(store);
    let refs = store.manifest.secret_refs();

    let environments: Vec<Value> = store
        .manifest
        .environments()
        .iter()
        .map(|env| {
            let variables: Vec<Value> = env
                .variables
                .iter()
                .map(|var| {
                    let reference = refs.iter().find(|r| {
                        r.name == var.name
                            && (r.environment.as_deref() == Some(env.name.as_str())
                                || r.environment.is_none())
                    });
                    if var.secret {
                        let available = reference
                            .map(|r| {
                                r.provider == SecretProvider::Env && std::env::var(&r.key).is_ok()
                            })
                            .unwrap_or(false);
                        json!({
                            "name": var.name,
                            "secret": true,
                            "disabled": var.disabled,
                            "value": null,
                            "displayValue": MASK,
                            "reference": reference.map(|r| json!({
                                "provider": r.provider,
                                "key": r.key,
                                "available": available,
                            })),
                        })
                    } else {
                        let raw = var.text_value().unwrap_or_default();
                        let redacted = redact_text(&raw, &secrets);
                        json!({
                            "name": var.name,
                            "secret": false,
                            "disabled": var.disabled,
                            "value": redacted,
                        })
                    }
                })
                .collect();
            json!({
                "name": env.name,
                "extends": env.extends,
                "color": env.color,
                "variables": variables,
            })
        })
        .collect();

    let secret_refs: Vec<Value> = refs
        .iter()
        .map(|reference| {
            json!({
                "name": reference.name,
                "environment": reference.environment,
                "provider": reference.provider,
                "key": reference.key,
                "available": reference.provider == SecretProvider::Env
                    && std::env::var(&reference.key).is_ok(),
            })
        })
        .collect();

    json!({
        "defaultEnvironment": store.default_environment(),
        "environments": environments,
        "secretRefs": secret_refs,
    })
}

fn build_redacted_request_detail(store: &CollectionStore, request_id: &str) -> Result<Value> {
    let entry = store.request(request_id)?;
    let payload = store.request_payload(request_id)?;
    let folder_path: Vec<String> = store
        .folder_chain(entry.parent.as_deref())
        .into_iter()
        .map(|folder| folder.name.clone())
        .collect();
    let tags = store.request_tags(request_id).unwrap_or_default();
    let secrets = known_secret_values(store);

    let mut value = json!({
        "id": payload.id,
        "revision": payload.revision,
        "path": payload.path,
        "parentId": entry.parent,
        "folderPath": folder_path,
        "tags": tags,
        "request": payload.request,
    });
    redact_json(&mut value, &secrets);

    // Também mascara variáveis marcadas com `secret: true` na definição da requisição,
    // caso algum arquivo tenha sido editado manualmente com valor literal.
    if let Some(vars) = value
        .pointer_mut("/request/runtime/variables")
        .and_then(Value::as_array_mut)
    {
        for var in vars {
            if var.get("secret").and_then(Value::as_bool) == Some(true) {
                if let Some(obj) = var.as_object_mut() {
                    obj.insert("value".into(), Value::String(MASK.into()));
                }
            }
        }
    }

    // E mascara cabeçalhos sensíveis (Authorization, Cookie, X-Api-Key, etc.)
    if let Some(headers) = value
        .pointer_mut("/request/http/headers")
        .and_then(Value::as_array_mut)
    {
        for header in headers {
            let is_sensitive = header
                .get("name")
                .and_then(Value::as_str)
                .map(crate::redact::is_sensitive_name)
                .unwrap_or(false);
            if is_sensitive {
                if let Some(val) = header.get("value").and_then(Value::as_str) {
                    // Preserva templates como `Bearer {{token}}` se não contiverem o segredo literal,
                    // mas se contiver segredo ou valor fixo sem template, aplica redaction.
                    if !val.contains("{{") {
                        if let Some(obj) = header.as_object_mut() {
                            obj.insert("value".into(), Value::String(MASK.into()));
                        }
                    }
                }
            }
        }
    }

    Ok(value)
}

fn discover_root(path: &Path) -> PathBuf {
    let mut current = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    if current.is_file() {
        current.pop();
    }
    loop {
        if current.join("opencollection.yml").is_file()
            || current.join("opencollection.yaml").is_file()
        {
            return current;
        }
        if !current.pop() {
            return path.to_path_buf();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{SecretRef, Variable};
    use crate::store::init_collection;

    fn setup_state() -> (tempfile::TempDir, AppState) {
        let dir = tempfile::tempdir().unwrap();
        let mut store = init_collection(dir.path(), "Coleção MCP").unwrap();
        unsafe {
            std::env::set_var("REQLIVO_MCP_TEST_SECRET", "segredo-super-confidencial-123");
        }
        store
            .upsert_environment(
                "dev",
                vec![
                    Variable::plain("baseUrl", "http://127.0.0.1:18080"),
                    Variable::secret("apiToken"),
                ],
                vec![SecretRef {
                    name: "apiToken".into(),
                    environment: Some("dev".into()),
                    provider: SecretProvider::Env,
                    key: "REQLIVO_MCP_TEST_SECRET".into(),
                    description: None,
                    extra: Default::default(),
                }],
                None,
            )
            .unwrap();
        let state = AppState::new(store);
        (dir, state)
    }

    #[tokio::test]
    async fn mcp_initialize_and_notifications() {
        let (_dir, state) = setup_state();

        let init_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "test-client", "version": "1.0.0" }
            }
        });
        let resp = handle_rpc_message(&state, &init_req.to_string())
            .await
            .expect("initialize deve retornar resposta");
        assert_eq!(resp["id"], 1);
        assert_eq!(resp["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(resp["result"]["serverInfo"]["name"], "reqlivo-mcp");
        assert!(resp["result"]["capabilities"]["tools"].is_object());
        assert!(resp["result"]["capabilities"]["resources"].is_object());
        assert!(resp["result"]["capabilities"]["prompts"].is_object());

        // Notificação sem id não deve produzir resposta
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        });
        assert!(
            handle_rpc_message(&state, &notif.to_string())
                .await
                .is_none()
        );
    }

    #[tokio::test]
    async fn mcp_tools_list_exposes_expected_tools() {
        let (_dir, state) = setup_state();
        let req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list"
        });
        let resp = handle_rpc_message(&state, &req.to_string()).await.unwrap();
        let tools = resp["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .collect();

        for expected in [
            "collection_info",
            "list_requests",
            "get_request",
            "create_request",
            "update_request",
            "delete_request",
            "send_request",
            "run_collection",
            "list_environments",
            "validate_collection",
        ] {
            assert!(
                names.contains(&expected),
                "ferramenta '{expected}' ausente em tools/list"
            );
        }
    }

    #[tokio::test]
    async fn mcp_tools_call_crud_and_validation() {
        let (_dir, state) = setup_state();

        // 1. collection_info
        let info_resp = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "collection_info",
                    "arguments": {}
                }
            })
            .to_string(),
        )
        .await
        .unwrap();
        assert_eq!(info_resp["result"]["isError"], false);
        let info_text = info_resp["result"]["content"][0]["text"].as_str().unwrap();
        let info_val: Value = serde_json::from_str(info_text).unwrap();
        assert_eq!(info_val["name"], "Coleção MCP");
        assert_eq!(info_val["valid"], true);

        // 2. create_request
        let create_resp = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": "create_request",
                    "arguments": {
                        "name": "Listar Usuários",
                        "method": "POST",
                        "url": "{{baseUrl}}/users",
                        "headers": [
                            { "name": "Authorization", "value": "Bearer segredo-super-confidencial-123" },
                            { "name": "X-Custom", "value": "token=segredo-super-confidencial-123" }
                        ],
                        "body": {
                            "type": "json",
                            "data": "{\"hello\":\"world\"}"
                        }
                    }
                }
            })
            .to_string(),
        )
        .await
        .unwrap();
        assert_eq!(create_resp["result"]["isError"], false);
        let created_text = create_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap();
        assert!(!created_text.contains("segredo-super-confidencial-123"));
        let created_val: Value = serde_json::from_str(created_text).unwrap();
        let req_id = created_val["id"].as_str().unwrap().to_string();

        // 3. list_requests
        let list_resp = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "list_requests",
                    "arguments": {}
                }
            })
            .to_string(),
        )
        .await
        .unwrap();
        assert_eq!(list_resp["result"]["isError"], false);
        let list_val: Value =
            serde_json::from_str(list_resp["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        let reqs = list_val["requests"].as_array().unwrap();
        assert!(reqs.iter().any(|r| r["id"] == req_id));

        // 4. get_request (garantindo redaction de segredos)
        let get_resp = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 13,
                "method": "tools/call",
                "params": {
                    "name": "get_request",
                    "arguments": { "request_id": req_id }
                }
            })
            .to_string(),
        )
        .await
        .unwrap();
        assert_eq!(get_resp["result"]["isError"], false);
        let get_text = get_resp["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            !get_text.contains("segredo-super-confidencial-123"),
            "get_request não deve vazar segredo conhecido"
        );
        let get_val: Value = serde_json::from_str(get_text).unwrap();
        assert_eq!(get_val["request"]["info"]["name"], "Listar Usuários");

        // 5. update_request
        let update_resp = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 14,
                "method": "tools/call",
                "params": {
                    "name": "update_request",
                    "arguments": {
                        "request_id": req_id,
                        "name": "Listar Usuários v2",
                        "method": "GET"
                    }
                }
            })
            .to_string(),
        )
        .await
        .unwrap();
        assert_eq!(update_resp["result"]["isError"], false);
        let updated_val: Value = serde_json::from_str(
            update_resp["result"]["content"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(updated_val["request"]["info"]["name"], "Listar Usuários v2");
        assert_eq!(updated_val["request"]["http"]["method"], "GET");

        // 6. validate_collection
        let val_resp = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 15,
                "method": "tools/call",
                "params": {
                    "name": "validate_collection",
                    "arguments": {}
                }
            })
            .to_string(),
        )
        .await
        .unwrap();
        assert_eq!(val_resp["result"]["isError"], false);
        let val_json: Value =
            serde_json::from_str(val_resp["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(val_json["valid"], true);

        // 7. delete_request
        let del_resp = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 16,
                "method": "tools/call",
                "params": {
                    "name": "delete_request",
                    "arguments": { "request_id": req_id }
                }
            })
            .to_string(),
        )
        .await
        .unwrap();
        assert_eq!(del_resp["result"]["isError"], false);
    }

    #[tokio::test]
    async fn mcp_list_environments_and_resources_never_leak_secrets() {
        let (_dir, state) = setup_state();

        // list_environments
        let env_resp = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 20,
                "method": "tools/call",
                "params": {
                    "name": "list_environments",
                    "arguments": {}
                }
            })
            .to_string(),
        )
        .await
        .unwrap();
        assert_eq!(env_resp["result"]["isError"], false);
        let env_text = env_resp["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            !env_text.contains("segredo-super-confidencial-123"),
            "list_environments não pode conter o valor do segredo"
        );
        let env_val: Value = serde_json::from_str(env_text).unwrap();
        let vars = env_val["environments"][0]["variables"].as_array().unwrap();
        let secret_var = vars.iter().find(|v| v["name"] == "apiToken").unwrap();
        assert_eq!(secret_var["secret"], true);
        assert!(secret_var["value"].is_null());
        assert_eq!(secret_var["reference"]["available"], true);

        // resources/list
        let res_list = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 21,
                "method": "resources/list"
            })
            .to_string(),
        )
        .await
        .unwrap();
        let resources = res_list["result"]["resources"].as_array().unwrap();
        assert_eq!(resources.len(), 4);

        // resources/read para cada recurso
        for uri in [
            "reqlivo://collection/manifest",
            "reqlivo://collection/tree",
            "reqlivo://collection/environments",
            "reqlivo://collection/history",
        ] {
            let read_resp = handle_rpc_message(
                &state,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 22,
                    "method": "resources/read",
                    "params": { "uri": uri }
                })
                .to_string(),
            )
            .await
            .unwrap();
            let text = read_resp["result"]["contents"][0]["text"].as_str().unwrap();
            assert!(
                !text.contains("segredo-super-confidencial-123"),
                "recurso {uri} vazou segredo"
            );
        }
    }

    #[tokio::test]
    async fn mcp_prompts_and_error_handling_keep_server_alive() {
        let (_dir, state) = setup_state();

        // prompts/list
        let list_resp = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 30,
                "method": "prompts/list"
            })
            .to_string(),
        )
        .await
        .unwrap();
        let prompts = list_resp["result"]["prompts"].as_array().unwrap();
        assert!(prompts.iter().any(|p| p["name"] == "inspect_collection"));
        assert!(prompts.iter().any(|p| p["name"] == "debug_request"));

        // prompts/get inspect_collection
        let get_prompt = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 31,
                "method": "prompts/get",
                "params": { "name": "inspect_collection" }
            })
            .to_string(),
        )
        .await
        .unwrap();
        assert_eq!(get_prompt["result"]["messages"][0]["role"], "user");

        // tools/call com erro de domínio (request_id inexistente) retorna isError: true sem quebrar JSON-RPC
        let err_call = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 32,
                "method": "tools/call",
                "params": {
                    "name": "get_request",
                    "arguments": { "request_id": "req_inexistente" }
                }
            })
            .to_string(),
        )
        .await
        .unwrap();
        assert_eq!(err_call["result"]["isError"], true);

        // ping continua funcionando após erro de domínio
        let ping_resp = handle_rpc_message(
            &state,
            &json!({
                "jsonrpc": "2.0",
                "id": 33,
                "method": "ping"
            })
            .to_string(),
        )
        .await
        .unwrap();
        assert_eq!(ping_resp["result"], json!({}));
    }
}
