#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use reqlivo::desktop::{IpcResponse, dispatch, dispatch_with_progress};
use reqlivo::error::ErrorCategory;
use reqlivo::migration::{self, Inspection};
use reqlivo::server::AppState;
use reqlivo::store::{CollectionStore, init_collection};
use reqlivo::transport::{ResponseProgressEvent, ResponseProgressSink};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::{Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_dialog::MessageDialogButtons;
use tokio::sync::RwLock;

/// Coleção selecionada que ainda não pode ser aberta sem confirmação humana.
#[derive(Debug, Clone)]
struct PendingCollection {
    root: PathBuf,
    inspection: Option<Inspection>,
    error: Option<String>,
}

struct DesktopState {
    application: RwLock<Option<AppState>>,
    pending: RwLock<Option<PendingCollection>>,
    last_collection: PathBuf,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CollectionStatus {
    status: &'static str,
    root: Option<String>,
    name: Option<String>,
    inspection: Option<Inspection>,
    error: Option<String>,
    /// Há uma coleção anterior ainda ativa por trás da tela de recuperação.
    previous_active: bool,
}

impl CollectionStatus {
    async fn ready(state: &DesktopState) -> Self {
        let application = state.application.read().await;
        match application.as_ref() {
            Some(application) => {
                let store = application.store.read().await;
                Self {
                    status: "ready",
                    root: Some(store.root.display().to_string()),
                    name: Some(store.manifest.info.name.clone()),
                    inspection: None,
                    error: None,
                    previous_active: true,
                }
            }
            None => Self {
                status: "empty",
                root: None,
                name: None,
                inspection: None,
                error: None,
                previous_active: false,
            },
        }
    }

    async fn pending(state: &DesktopState) -> Option<Self> {
        let pending = state.pending.read().await;
        if let Some(pending) = pending.as_ref() {
            let previous_active = state.application.read().await.is_some();
            return Some(Self {
                status: "pending",
                root: Some(pending.root.display().to_string()),
                name: None,
                inspection: pending.inspection.clone(),
                error: pending.error.clone(),
                previous_active,
            });
        }
        None
    }
}

#[tauri::command]
async fn confirm_action(app: tauri::AppHandle, message: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .message(message)
            .title("Reqlivo")
            .buttons(MessageDialogButtons::OkCancel)
            .blocking_show()
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
async fn close_window(app: tauri::AppHandle, state: State<'_, DesktopState>) -> Result<(), String> {
    if let Some(application) = state.application.read().await.as_ref() {
        application.cancel_all().await;
    }
    if let Some(window) = app.get_webview_window("main") {
        window.destroy().map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn api_request(
    state: State<'_, DesktopState>,
    path: String,
    method: String,
    body: Option<Value>,
) -> Result<IpcResponse, String> {
    let application = state.application.read().await;
    let Some(application) = application.as_ref() else {
        return Err(
            "nenhuma coleção ativa; confirme ou cancele a migração antes de continuar".into(),
        );
    };
    dispatch(application.clone(), path, method, body).await
}

#[tauri::command]
async fn api_request_with_progress(
    state: State<'_, DesktopState>,
    path: String,
    method: String,
    body: Option<Value>,
    on_progress: tauri::ipc::Channel<ResponseProgressEvent>,
) -> Result<IpcResponse, String> {
    let application = state.application.read().await;
    let Some(application) = application.as_ref() else {
        return Err(
            "nenhuma coleção ativa; confirme ou cancele a migração antes de continuar".into(),
        );
    };
    let progress = ResponseProgressSink::new(move |event| {
        // Fechar a WebView não invalida uma resposta HTTP já recebida.
        let _ = on_progress.send(event);
    });
    dispatch_with_progress(application.clone(), path, method, body, Some(progress)).await
}

#[tauri::command]
async fn collection_status(state: State<'_, DesktopState>) -> Result<CollectionStatus, String> {
    if let Some(status) = CollectionStatus::pending(&state).await {
        return Ok(status);
    }
    Ok(CollectionStatus::ready(&state).await)
}

fn describe_pending(root: PathBuf, error: reqlivo::Error) -> PendingCollection {
    let inspection = migration::inspect(&root).ok();
    PendingCollection {
        root,
        inspection,
        error: Some(error.to_string()),
    }
}

#[tauri::command]
async fn open_collection(
    app: tauri::AppHandle,
    state: State<'_, DesktopState>,
) -> Result<Option<CollectionStatus>, String> {
    let folder = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("Abrir coleção OpenCollection")
            .blocking_pick_folder()
    })
    .await
    .map_err(|error| error.to_string())?;
    let Some(folder) = folder else {
        return Ok(None);
    };
    let path = folder.into_path().map_err(|error| error.to_string())?;
    let status = match CollectionStore::open(&path) {
        Ok(store) => {
            std::fs::write(&state.last_collection, path.to_string_lossy().as_bytes())
                .map_err(|error| error.to_string())?;
            let mut application = state.application.write().await;
            if let Some(previous) = application.as_ref() {
                previous.cancel_all().await;
            }
            *application = Some(AppState::new(store));
            *state.pending.write().await = None;
            drop(application);
            Ok(CollectionStatus::ready(&state).await)
        }
        Err(error) if error.info().category == ErrorCategory::Conflict => {
            let inspection = migration::inspect(&path).ok();
            let pending = PendingCollection {
                root: path,
                inspection,
                error: Some(error.to_string()),
            };
            *state.pending.write().await = Some(pending);
            Ok(CollectionStatus::pending(&state)
                .await
                .unwrap_or(CollectionStatus {
                    status: "pending",
                    root: None,
                    name: None,
                    inspection: None,
                    error: Some(error.to_string()),
                    previous_active: false,
                }))
        }
        Err(error) => {
            *state.pending.write().await = Some(describe_pending(path, error));
            Ok(CollectionStatus::pending(&state)
                .await
                .expect("pending recém-definido"))
        }
    };
    status.map(Some)
}

#[tauri::command]
async fn create_collection(
    app: tauri::AppHandle,
    state: State<'_, DesktopState>,
) -> Result<Option<CollectionStatus>, String> {
    let folder = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("Criar nova coleção — selecione uma pasta vazia")
            .blocking_pick_folder()
    })
    .await
    .map_err(|error| error.to_string())?;
    let Some(folder) = folder else {
        return Ok(None);
    };
    let path = folder.into_path().map_err(|error| error.to_string())?;
    let store = init_collection(&path, "Minha API").map_err(|error| error.to_string())?;
    std::fs::write(&state.last_collection, path.to_string_lossy().as_bytes())
        .map_err(|error| error.to_string())?;
    {
        let mut application = state.application.write().await;
        if let Some(previous) = application.as_ref() {
            previous.cancel_all().await;
        }
        *application = Some(AppState::new(store));
    }
    *state.pending.write().await = None;
    Ok(Some(CollectionStatus::ready(&state).await))
}

/// Somente origem local: não envia HTTP, credenciais, scripts ou dados da coleção.
fn local_target(url: &str) -> Option<(String, Vec<SocketAddr>)> {
    let (scheme, rest) = url.split_once("://")?;
    let default_port = match scheme {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let (host, port) = if let Some(ipv6) = authority.strip_prefix('[') {
        let (host, suffix) = ipv6.split_once(']')?;
        let port = if suffix.is_empty() {
            default_port
        } else {
            suffix.strip_prefix(':')?.parse().ok()?
        };
        (host, port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        (host, port.parse().ok()?)
    } else {
        (authority, default_port)
    };
    let addresses = if host.eq_ignore_ascii_case("localhost") {
        vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port),
        ]
    } else {
        let ip: IpAddr = host.parse().ok()?;
        if !ip.is_loopback() {
            return None;
        }
        vec![SocketAddr::new(ip, port)]
    };
    let label = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    Some((label, addresses))
}

fn unavailable_targets(targets: BTreeMap<String, Vec<SocketAddr>>) -> Vec<String> {
    targets
        .into_iter()
        .filter_map(|(label, addresses)| {
            let reachable = addresses.iter().any(|address| {
                TcpStream::connect_timeout(address, Duration::from_millis(250)).is_ok()
            });
            (!reachable).then_some(label)
        })
        .collect()
}

fn collection_local_targets(
    store: &CollectionStore,
    environment: Option<&str>,
) -> BTreeMap<String, Vec<SocketAddr>> {
    let mut targets = BTreeMap::new();
    for request in store.requests.values() {
        let Ok(input) = store.scope_input(&request.id, environment, &BTreeMap::new()) else {
            continue;
        };
        let resolver = reqlivo::variables::Resolver::build(input);
        let Ok(url) = resolver.resolve(&request.file.http.url) else {
            continue;
        };
        if let Some((label, addresses)) = local_target(&url) {
            targets.insert(label, addresses);
        }
    }
    targets
}

#[tauri::command]
async fn local_target_status(
    state: State<'_, DesktopState>,
    environment: Option<String>,
) -> Result<Value, String> {
    let (targets, demo, directory) = {
        let application = state.application.read().await;
        let Some(application) = application.as_ref() else {
            return Ok(json!({"unavailable": [], "demo": false}));
        };
        let store = application.store.read().await;
        let environment = environment.or_else(|| store.default_environment());
        let targets = collection_local_targets(&store, environment.as_deref());
        let demo = store.root.ends_with(Path::new("examples").join("demo"));
        let directory = demo.then(|| {
            let root = store
                .root
                .canonicalize()
                .unwrap_or_else(|_| store.root.clone());
            root.parent()
                .and_then(Path::parent)
                .unwrap_or(&root)
                .display()
                .to_string()
        });
        (targets, demo, directory)
    };
    // Paraleliza origens distintas para não atrasar a abertura da interface.
    let mut probes = Vec::new();
    for (label, addresses) in targets {
        probes.push(tauri::async_runtime::spawn_blocking(move || {
            unavailable_targets(BTreeMap::from([(label, addresses)]))
        }));
    }
    let mut unavailable = BTreeSet::new();
    for probe in probes {
        unavailable.extend(probe.await.map_err(|error| error.to_string())?);
    }
    Ok(json!({"unavailable": unavailable, "demo": demo, "demoDirectory": directory}))
}

#[tauri::command]
async fn migration_inspect(state: State<'_, DesktopState>) -> Result<Value, String> {
    let pending = state.pending.read().await;
    if let Some(pending) = pending.as_ref() {
        let inspection = migration::inspect(&pending.root).map_err(|error| error.to_string())?;
        return Ok(json!({
            "root": pending.root.display().to_string(),
            "inspection": inspection,
            "operations": migration::list_operations(&pending.root).map_err(|error| error.to_string())?,
            "previousError": pending.error,
        }));
    }
    drop(pending);
    let application = state.application.read().await;
    let Some(application) = application.as_ref() else {
        return Err("nenhuma coleção selecionada".into());
    };
    Ok(json!({
        "root": application.root.display().to_string(),
        "inspection": migration::inspect(&application.root).map_err(|error| error.to_string())?,
        "operations": migration::list_operations(&application.root).map_err(|error| error.to_string())?,
    }))
}

#[tauri::command]
async fn migration_apply(
    state: State<'_, DesktopState>,
    plan_id: String,
    revision: Option<String>,
) -> Result<CollectionStatus, String> {
    let root = {
        let pending = state.pending.read().await;
        match pending.as_ref() {
            Some(pending) => pending.root.clone(),
            None => {
                return Err("nenhuma migração pendente para aplicar".into());
            }
        }
    };
    if let Some(expected) = revision.as_deref() {
        let operations = migration::list_operations(&root).map_err(|error| error.to_string())?;
        let current = operations
            .iter()
            .find(|operation| operation.id == plan_id)
            .and_then(|operation| operation.revision.as_deref());
        if current != Some(expected) {
            return Err("o plano mudou desde a inspeção; inspecione novamente".into());
        }
    }
    migration::apply(&root, &plan_id).map_err(|error| error.to_string())?;
    let store = CollectionStore::open(&root).map_err(|error| error.to_string())?;
    {
        let mut application = state.application.write().await;
        if let Some(previous) = application.as_ref() {
            previous.cancel_all().await;
        }
        *application = Some(AppState::new(store));
    }
    *state.pending.write().await = None;
    std::fs::write(&state.last_collection, root.to_string_lossy().as_bytes())
        .map_err(|error| error.to_string())?;
    Ok(CollectionStatus::ready(&state).await)
}

#[tauri::command]
async fn migration_rollback(
    state: State<'_, DesktopState>,
    plan_id: String,
    revision: Option<String>,
) -> Result<CollectionStatus, String> {
    let root = {
        let pending = state.pending.read().await;
        match pending.as_ref() {
            Some(pending) => pending.root.clone(),
            None => {
                let application = state.application.read().await;
                match application.as_ref() {
                    Some(application) => application.root.clone(),
                    None => return Err("nenhuma coleção ativa".into()),
                }
            }
        }
    };
    if let Some(expected) = revision.as_deref() {
        let operations = migration::list_operations(&root).map_err(|error| error.to_string())?;
        let current = operations
            .iter()
            .find(|operation| operation.id == plan_id)
            .and_then(|operation| operation.revision.as_deref());
        if current != Some(expected) {
            return Err("o plano mudou desde a inspeção; inspecione novamente".into());
        }
    }
    migration::rollback(&root, &plan_id).map_err(|error| error.to_string())?;
    *state.application.write().await = None;
    *state.pending.write().await = Some(PendingCollection {
        inspection: migration::inspect(&root).ok(),
        root,
        error: Some("rollback concluído; confirme a nova migração para reabrir".into()),
    });
    Ok(CollectionStatus::pending(&state)
        .await
        .expect("pending recém-definido"))
}

#[tauri::command]
async fn cancel_pending(state: State<'_, DesktopState>) -> Result<CollectionStatus, String> {
    *state.pending.write().await = None;
    Ok(CollectionStatus::ready(&state).await)
}

#[tauri::command]
async fn save_export(app: tauri::AppHandle, content: String) -> Result<bool, String> {
    let file = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("Salvar exportação")
            .set_file_name("export.txt")
            .blocking_save_file()
    })
    .await
    .map_err(|error| error.to_string())?;
    let Some(file) = file else { return Ok(false) };
    let path = file.into_path().map_err(|error| error.to_string())?;
    std::fs::write(path, content).map_err(|error| error.to_string())?;
    Ok(true)
}

fn boot_collection(
    explicit: Option<PathBuf>,
    last_collection: &Path,
    data: &Path,
) -> (Option<AppState>, Option<PendingCollection>) {
    let candidate = if let Some(path) = explicit {
        Some(reqlivo::desktop::collection_argument(
            path,
            std::env::var_os("APPIMAGE").is_some(),
            std::env::var_os("OWD").map(PathBuf::from),
            std::env::var_os("PWD").map(PathBuf::from),
        ))
    } else {
        std::fs::read_to_string(last_collection)
            .ok()
            .map(|path| PathBuf::from(path.trim()))
            .filter(|path| !path.as_os_str().is_empty())
    };

    if let Some(path) = candidate {
        return match CollectionStore::open(&path) {
            Ok(store) => (Some(AppState::new(store)), None),
            Err(error) => (None, Some(describe_pending(path, error))),
        };
    }

    let root = data.join("colecao");
    let store = if root.join("opencollection.yml").exists() {
        CollectionStore::open(&root)
    } else {
        init_collection(&root, "Minha API")
    };
    match store {
        Ok(store) => (Some(AppState::new(store)), None),
        Err(error) => (None, Some(describe_pending(root, error))),
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data)?;
            let last_collection = data.join("last-collection.txt");
            let mut args = std::env::args().skip(1);
            let explicit = match args.next().as_deref() {
                None => None,
                Some("--collection") => Some(PathBuf::from(
                    args.next().ok_or("--collection exige um diretório")?,
                )),
                Some(_) => return Err("uso: reqlivo-desktop [--collection <diretório>]".into()),
            };
            let (application, pending) = boot_collection(explicit, &last_collection, &data);
            if let Some(store) = application.as_ref().and_then(|application| {
                application
                    .store
                    .try_read()
                    .ok()
                    .map(|store| store.root.to_string_lossy().to_string())
            }) {
                let _ = std::fs::write(&last_collection, store.as_bytes());
            }
            app.manage(DesktopState {
                application: RwLock::new(application),
                pending: RwLock::new(pending),
                last_collection,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            api_request,
            api_request_with_progress,
            collection_status,
            open_collection,
            create_collection,
            local_target_status,
            migration_inspect,
            migration_apply,
            migration_rollback,
            cancel_pending,
            save_export,
            confirm_action,
            close_window
        ])
        .run(tauri::generate_context!())
        .expect("não foi possível iniciar o Reqlivo");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn local_probe_only_accepts_loopback_http_origins() {
        for url in [
            "https://example.com/echo",
            "http://192.168.0.1/",
            "file:///tmp/demo",
            "http://localhost.evil/",
            "http://127.0.0.1:bad/",
        ] {
            assert!(local_target(url).is_none(), "{url}");
        }
        assert_eq!(
            local_target("http://user:secret@127.0.0.1:18080/echo?secret=1")
                .unwrap()
                .0,
            "127.0.0.1:18080"
        );
        assert_eq!(local_target("https://LOCALHOST/echo").unwrap().1.len(), 2);
        assert_eq!(
            local_target("http://[::1]:18080/echo").unwrap().0,
            "[::1]:18080"
        );
    }

    #[test]
    fn local_probe_distinguishes_closed_and_listening_ports() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let targets = BTreeMap::from([(address.to_string(), vec![address])]);
        assert!(unavailable_targets(targets.clone()).is_empty());
        drop(listener);
        assert_eq!(unavailable_targets(targets), vec![address.to_string()]);
    }

    #[test]
    fn demo_templates_resolve_and_repeated_origins_are_probed_once() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/demo");
        let store = CollectionStore::open(root).unwrap();
        let environment = store.default_environment();
        let targets = collection_local_targets(&store, environment.as_deref());
        assert_eq!(targets.len(), 1);
        assert!(targets.contains_key("127.0.0.1:18080"));
    }
}
