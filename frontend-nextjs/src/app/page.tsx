'use client';

/**
 * Three variants of the Reqlivo API Studio workspace, switchable via `?variant=A|B|C`
 * and a floating PrototypeSwitcher bar (Skill: prototype -> UI.md Sub-shape A).
 *
 * - Variant A ("Split Studio"): 3-pane side-by-side workspace (Tree | Request & Network/TLS Editor | Live Response Inspector)
 * - Variant B ("Classic Stack"): Vertical stacked Request + Response with collapsible transport cards
 * - Variant C ("Compact Focus"): Distraction-free Zen layout without sidebar, with command bar and transport pills
 */

import React, { useEffect, useMemo, useState } from 'react';
import {
  CollectionSettings,
  LayoutVariant,
  RequestFile,
  TlsConfig,
  ProxyConfig,
  createReqlivoBridge,
} from '../lib/reqlivo-bridge';

export interface StudioProps {
  initialVariant?: LayoutVariant;
}

export function PrototypeSwitcher({
  current,
  onSelect,
}: {
  current: LayoutVariant;
  onSelect: (variant: LayoutVariant) => void;
}) {
  const variants: Array<{ key: LayoutVariant; name: string }> = [
    { key: 'A', name: 'Split Studio (Lado a lado)' },
    { key: 'B', name: 'Classic Stack (Empilhado)' },
    { key: 'C', name: 'Compact Focus (Modo Foco)' },
  ];
  const index = variants.findIndex((item) => item.key === current);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable)
      ) {
        return;
      }
      if (event.key === 'ArrowLeft') {
        onSelect(variants[(index - 1 + variants.length) % variants.length].key);
      } else if (event.key === 'ArrowRight') {
        onSelect(variants[(index + 1) % variants.length].key);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [index, onSelect]);

  return (
    <div
      role="region"
      aria-label="Seletor de protótipo de layout"
      className="prototype-switcher"
    >
      <button
        type="button"
        className="btn btn-small"
        aria-label="Variante anterior"
        onClick={() => onSelect(variants[(index - 1 + variants.length) % variants.length].key)}
      >
        ←
      </button>
      <span className="prototype-label">
        Variante {current} ({variants[index]?.name})
      </span>
      <button
        type="button"
        className="btn btn-small"
        aria-label="Próxima variante"
        onClick={() => onSelect(variants[(index + 1) % variants.length].key)}
      >
        →
      </button>
    </div>
  );
}

export function NetworkTlsPanel({
  tls,
  proxy,
  onChangeTls,
  onChangeProxy,
}: {
  tls: TlsConfig;
  proxy: ProxyConfig;
  onChangeTls: (next: TlsConfig) => void;
  onChangeProxy: (next: ProxyConfig) => void;
}) {
  return (
    <div className="network-cards">
      <div className="network-card">
        <h3>Certificados TLS / mTLS</h3>
        <p className="hint">
          Suporta CA customizada, certificado de cliente mTLS (PEM) e variáveis{' '}
          <code>{'{{VAR}}'}</code>.
        </p>
        <div className="form-grid form-grid-2">
          <label>
            CA customizada (PEM)
            <input
              value={tls.caCertPath || ''}
              placeholder="certs/ca.pem ou {{CA_CERT}}"
              onChange={(e) => onChangeTls({ ...tls, caCertPath: e.target.value || null })}
            />
          </label>
          <label>
            Verificação de Certificado
            <select
              value={
                tls.insecureSkipVerify === null || tls.insecureSkipVerify === undefined
                  ? 'inherit'
                  : tls.insecureSkipVerify
                    ? 'insecure'
                    : 'strict'
              }
              onChange={(e) =>
                onChangeTls({
                  ...tls,
                  insecureSkipVerify:
                    e.target.value === 'inherit' ? null : e.target.value === 'insecure',
                })
              }
            >
              <option value="inherit">Herdar da coleção</option>
              <option value="strict">Validar certificado (seguro)</option>
              <option value="insecure">Ignorar verificação (insecure_skip_verify)</option>
            </select>
          </label>
          <label>
            Certificado de cliente mTLS (PEM)
            <input
              value={tls.clientCertPath || ''}
              placeholder="certs/client.pem"
              onChange={(e) => onChangeTls({ ...tls, clientCertPath: e.target.value || null })}
            />
          </label>
          <label>
            Chave privada do cliente mTLS (PEM)
            <input
              value={tls.clientKeyPath || ''}
              placeholder="certs/client.key"
              onChange={(e) => onChangeTls({ ...tls, clientKeyPath: e.target.value || null })}
            />
          </label>
        </div>
      </div>

      <div className="network-card">
        <h3>Proxy HTTP/HTTPS e Bypass</h3>
        <p className="hint">
          Configuração de proxy com autenticação Basic, lista <code>no_proxy</code> e respeito ao{' '}
          <code>offline_only</code>.
        </p>
        <label className="check-row">
          <input
            type="checkbox"
            checked={Boolean(proxy.disabled)}
            onChange={(e) => onChangeProxy({ ...proxy, disabled: e.target.checked })}
          />
          Desativar proxy nesta requisição (bypass direto)
        </label>
        <div className="form-grid form-grid-2">
          <label>
            URL do Proxy
            <input
              value={proxy.url || ''}
              placeholder="http://127.0.0.1:8888 ou {{PROXY_URL}}"
              onChange={(e) => onChangeProxy({ ...proxy, url: e.target.value || null })}
            />
          </label>
          <label>
            Hosts sem proxy (no_proxy)
            <input
              value={(proxy.noProxy || []).join(', ')}
              placeholder="localhost, 127.0.0.1, .interno"
              onChange={(e) =>
                onChangeProxy({
                  ...proxy,
                  noProxy: e.target.value
                    .split(',')
                    .map((s) => s.trim())
                    .filter(Boolean),
                })
              }
            />
          </label>
          <label>
            Usuário do Proxy
            <input
              value={proxy.username || ''}
              placeholder="{{PROXY_USER}}"
              onChange={(e) => onChangeProxy({ ...proxy, username: e.target.value || null })}
            />
          </label>
          <label>
            Senha do Proxy
            <input
              type="password"
              value={proxy.password || ''}
              placeholder="{{PROXY_PASS}}"
              onChange={(e) => onChangeProxy({ ...proxy, password: e.target.value || null })}
            />
          </label>
        </div>
      </div>
    </div>
  );
}

export default function ReqlivoNextStudio({ initialVariant = 'A' }: StudioProps) {
  const [variant, setVariant] = useState<LayoutVariant>(initialVariant);
  const [tls, setTls] = useState<TlsConfig>({});
  const [proxy, setProxy] = useState<ProxyConfig>({});
  const bridge = useMemo(() => createReqlivoBridge(), []);
  void bridge;

  const layoutMode = variant === 'A' ? 'split' : variant === 'B' ? 'stack' : 'focus';

  return (
    <div data-layout={layoutMode} className="reqlivo-next-shell">
      <NetworkTlsPanel
        tls={tls}
        proxy={proxy}
        onChangeTls={setTls}
        onChangeProxy={setProxy}
      />
      {process.env.NODE_ENV !== 'production' && (
        <PrototypeSwitcher current={variant} onSelect={setVariant} />
      )}
    </div>
  );
}
