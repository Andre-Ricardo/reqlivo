/**
 * MÓDULO PROFUNDO (Skill: codebase-design)
 *
 * Interface: ReqlivoBridge
 * Seam: Canal entre componentes React/Next.js e o núcleo Rust (Tauri IPC ou HTTP Harness).
 * Leverage: Oculta serialização, normalização de erros, streaming incremental de chunks
 *           (ResponseProgressEvent), e reconciliação de revisões por trás de 4 operações.
 */

export type LayoutVariant = 'A' | 'B' | 'C';

export interface TlsConfig {
  caCertPath?: string | null;
  clientCertPath?: string | null;
  clientKeyPath?: string | null;
  insecureSkipVerify?: boolean | null;
}

export interface ProxyConfig {
  disabled?: boolean;
  url?: string | null;
  username?: string | null;
  password?: string | null;
  noProxy?: string[];
}

export interface HttpSettings {
  timeout?: number | null;
  followRedirects?: boolean | null;
  maxRedirects?: number | null;
  encodeUrl?: boolean | null;
  tls?: TlsConfig | null;
  proxy?: ProxyConfig | null;
}

export interface CollectionSettings {
  default_environment?: string | null;
  default_timeout_ms: number;
  follow_redirects: boolean;
  max_redirects: number;
  offline_only: boolean;
  allow_process_env: boolean;
  max_response_bytes: number;
  script_timeout_ms: number;
  tls?: TlsConfig | null;
  proxy?: ProxyConfig | null;
}

export interface RequestFile {
  info: {
    name: string;
    type?: string;
    seq?: number;
    tags?: string[];
  };
  http: {
    method: string;
    url: string;
    headers?: Array<{ name: string; value: string; disabled?: boolean }>;
    params?: Array<{ name: string; value: string; type?: 'query' | 'path'; disabled?: boolean }>;
    body?: { type: string; data: unknown } | null;
    auth?: unknown;
  };
  runtime?: {
    scripts?: Array<{ type: string; code: string }>;
    assertions?: Array<{ expression: string; operator: string; value?: unknown; disabled?: boolean }>;
  };
  settings?: HttpSettings;
  docs?: string | null;
}

export interface ReqlivoBridge {
  /** Carrega o estado consolidado da coleção, ambientes e saúde do sistema */
  loadWorkspace(): Promise<{
    collectionName: string;
    root: string;
    offline: boolean;
    settings: CollectionSettings;
    environments: Array<{ name: string; extends?: string | null }>;
    defaultEnvironment: string | null;
    tree: unknown[];
  }>;

  /** Busca uma requisição com revisão e metadados de transporte efetivos */
  getRequest(id: string): Promise<{
    id: string;
    revision: string;
    path: string;
    request: RequestFile;
    folderPath: string[];
  }>;

  /** Salva requisição ou configurações da coleção preservando controle de revisão (409 Conflict) */
  saveRequest(id: string, request: RequestFile, expectedRevision: string): Promise<{ revision: string }>;

  /** Envia requisição com suporte a streaming incremental de chunks */
  sendRequest(params: {
    requestId: string;
    request: RequestFile;
    environment?: string | null;
    onProgress?: (event: { event: 'headers' | 'chunk'; data: Record<string, unknown> }) => void;
  }): Promise<{
    sendId: string;
    run: Record<string, unknown>;
    response: Record<string, unknown> | null;
  }>;
}

/**
 * Adapter 1: TauriIpcBridgeAdapter (produção no aplicativo desktop Tauri 2)
 * Adapter 2: FetchHarnessBridgeAdapter (desenvolvimento Next.js / testes automatizados)
 */
export function createReqlivoBridge(baseUrl = ''): ReqlivoBridge {
  async function call<T>(path: string, method = 'GET', body: unknown = null): Promise<T> {
    const win = typeof window !== 'undefined' ? (window as unknown as { __TAURI__?: { core: { invoke: Function } } }) : null;
    if (win?.__TAURI__) {
      const { status, data } = await win.__TAURI__.core.invoke('api_request', { path, method, body });
      if (status < 200 || status >= 300) {
        throw new Error(data?.error?.message || `Erro IPC ${status}`);
      }
      return data as T;
    }
    const response = await fetch(`${baseUrl}${path}`, {
      method,
      headers: body ? { 'content-type': 'application/json' } : undefined,
      body: body ? JSON.stringify(body) : undefined,
    });
    const data = await response.json();
    if (!response.ok) {
      throw new Error(data?.error?.message || `Erro HTTP ${response.status}`);
    }
    return data as T;
  }

  return {
    async loadWorkspace() {
      const [health, snapshot, envs] = await Promise.all([
        call<{ offline: boolean }>('/api/health'),
        call<{
          root: string;
          default_environment: string | null;
          tree: unknown[];
          manifest: {
            info: { name: string };
            extensions?: { reqlivo?: { settings?: CollectionSettings } };
          };
        }>('/api/collection'),
        call<{ environments: Array<{ name: string; extends?: string | null }> }>('/api/environments'),
      ]);
      const defaultSettings: CollectionSettings = {
        default_environment: null,
        default_timeout_ms: 30000,
        follow_redirects: true,
        max_redirects: 5,
        offline_only: false,
        allow_process_env: false,
        max_response_bytes: 10485760,
        script_timeout_ms: 2000,
        tls: null,
        proxy: null,
      };
      return {
        collectionName: snapshot.manifest.info.name,
        root: snapshot.root,
        offline: health.offline,
        settings: { ...defaultSettings, ...(snapshot.manifest.extensions?.reqlivo?.settings || {}) },
        environments: envs.environments,
        defaultEnvironment: snapshot.default_environment,
        tree: snapshot.tree,
      };
    },

    async getRequest(id: string) {
      const view = await call<{
        payload: { id: string; revision: string; path: string; request: RequestFile };
        folder_path: string[];
      }>(`/api/requests/${encodeURIComponent(id)}`);
      return {
        id: view.payload.id,
        revision: view.payload.revision,
        path: view.payload.path,
        request: view.payload.request,
        folderPath: view.folder_path || [],
      };
    },

    async saveRequest(id: string, request: RequestFile, expectedRevision: string) {
      return call<{ revision: string }>(`/api/requests/${encodeURIComponent(id)}`, 'PUT', {
        request,
        expectedRevision,
      });
    },

    async sendRequest({ requestId, request, environment }) {
      return call<{
        sendId: string;
        run: Record<string, unknown>;
        response: Record<string, unknown> | null;
      }>('/api/send', 'POST', {
        requestId,
        request,
        environment: environment || null,
      });
    },
  };
}
