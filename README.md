# Reqlivo

**Suas APIs. Seus arquivos. Seu controle.**

[![Versão 0.5.0](https://img.shields.io/badge/vers%C3%A3o-0.5.0-6366f1)](https://github.com/Andre-Ricardo/reqlivo/releases/tag/v0.5.0)
[![CI](https://img.shields.io/github/actions/workflow/status/Andre-Ricardo/reqlivo/ci.yml?branch=main&label=CI)](https://github.com/Andre-Ricardo/reqlivo/actions/workflows/ci.yml)
[![Licença MIT](https://img.shields.io/badge/licen%C3%A7a-MIT-blue)](LICENSE)
[![Linux e Windows](https://img.shields.io/badge/desktop-Linux%20%7C%20Windows-0ea5e9)](docs/desktop.md)
[![OpenCollection 1.0.0](https://img.shields.io/badge/OpenCollection-1.0.0-22c55e)](docs/formato.md)

Cliente de APIs **local-first, sem conta e baseado em arquivos**. Organize requisições, teste respostas e automatize coleções pela CLI, pelo aplicativo desktop ou por agentes de IA — com o mesmo núcleo Rust.

[**Baixar a versão 0.5.0**](https://github.com/Andre-Ricardo/reqlivo/releases/tag/v0.5.0) · [Documentação](https://andre-ricardo.github.io/reqlivo/) · [Contribuir](CONTRIBUTING.md) · [Reportar problema](https://github.com/Andre-Ricardo/reqlivo/issues)

![Interface desktop do Reqlivo no Linux, com árvore de coleção à esquerda, editor de requisição e painel de resposta](docs/assets/reqlivo-desktop-linux.png)

*Aplicativo no Linux, captura de 1600 × 1000. Prints adicionais estão em `evidencias/` no repositório de investigação que acompanha o projeto.*

## ✨ Por que Reqlivo?

- **Local desde o primeiro uso.** Coleções em YAML legível, prontas para versionar no Git e revisar junto com o código.
- **Comece sem criar conta.** Abra uma pasta e trabalhe; autenticação às APIs de destino continua disponível.
- **Formato aberto.** Leia e grave **OpenCollection 1.0.0**, com recursos próprios em `extensions.reqlivo` e importadores para trazer suas coleções.
- **Um núcleo, vários fluxos.** Rust compartilha o modelo e a execução entre CLI, desktop Tauri 2 e servidor MCP.

Inspirado no Insomnia e no Bruno, o Reqlivo é independente e não tem afiliação com esses produtos. A versão **0.5.0** é um MVP funcional; consulte o [escopo](docs/mvp.md) e as [limitações](docs/limitacoes.md) para conhecer os limites de compatibilidade e validação.

## 🧰 Funcionalidades

| Área | O que você pode fazer |
|---|---|
| **HTTP e respostas** | Métodos, query/path params, headers e corpos JSON, texto, XML, SPARQL, formulário e multipart. Status, tempo, tamanho, URL final, redirecionamentos e truncamento. Resposta incremental no envio interativo, com headers e corpo durante a leitura, contador de bytes e UTF-8 preservado entre blocos. |
| **Ambientes e autenticação** | Variáveis com precedência runtime → requisição → pasta → ambiente (pai→filho) → coleção. Basic, Bearer e API key em header/query, com herança de pasta e coleção. |
| **Scripts e testes** | Pré-requisição, pós-resposta e testes JavaScript síncronos em QuickJS, com timeout e limites de memória/pilha. Asserções declarativas em `runtime.assertions`. |
| **Runner** | Relatórios, filtros por ambiente/tag/pasta/requisição, hash determinístico, cancelamento e histórico local. |
| **Importação e exportação** | Importe cURL, Postman v2.1, OpenCollection e OpenAPI 2.0/3.x. Exporte cURL, Postman, OpenCollection ou projeto sanitizado; revise os avisos de conversão. |
| **Persistência e recuperação** | Autosave de rascunhos, recuperação de órfãos e guarda de navegação. Reconciliação externa por hash, recarga assistida, conflito de revisão e lixeira restaurável por ID. Migrações com inspeção somente-leitura, backup verificável e rollback. |
| **Segurança** | Segredos por referência (`provider: env` e `provider: file`), mascaramento de logs/relatórios/exportações e modo offline que bloqueia destinos externos e redirecionamentos. |
| **Transporte avançado** | CA customizada, certificado de cliente PEM para TLS/mTLS e opção explícita `insecure_skip_verify`. Proxy HTTP/HTTPS com Basic, `no_proxy` e bypass por requisição. |
| **MCP** | JSON-RPC 2.0 sobre stdio: **10 tools, 4 resources e 2 prompts** para conectar coleções a agentes e IDEs. |
| **Desktop e acessibilidade** | Tauri 2 para Linux/Windows, IPC local, navegação por teclado, foco visível, diálogos nativos e ARIA. A auditoria com leitor de tela permanece pendente. |

## 🚀 Início Rápido

### Instalar ou compilar

Baixe os [instaladores Linux e Windows](https://github.com/Andre-Ricardo/reqlivo/releases/tag/v0.5.0) ou compile a partir do código. Consulte os [pré-requisitos completos do desktop](docs/desktop.md).

| Requisito | Quando é necessário |
|---|---|
| Rust estável recente, mínimo declarado **1.85** (edição 2024) | Compilar a CLI e o núcleo. |
| Node.js **22** e npm | Desenvolver e compilar o desktop. |
| WebKitGTK **4.1** no Linux; WebView2 no Windows | Executar o desktop; veja também as dependências de build no guia. |
| Python **3** | Servidor sintético de demonstração e testes manuais. |

```bash
git clone https://github.com/Andre-Ricardo/reqlivo.git
cd reqlivo
cargo build --release --locked
cargo test --locked
```

Crie uma coleção e abra o aplicativo:

```bash
cargo run -- --collection minha-api init --name "Minha API"
npm ci
npm run desktop:dev -- -- --collection minha-api
```

Sem argumentos, o app reabre a última coleção ou cria uma nos dados locais do aplicativo. **Abrir coleção** permite selecionar outra pasta pelo diálogo nativo.

### Experimentar a demonstração

[`examples/demo`](examples/demo) inclui pastas, autenticação herdada, scripts, asserções e um segredo referenciado. Em um terminal, inicie o servidor HTTP sintético em loopback:

```bash
python3 examples/servidor_demo.py
```

Em outro terminal, valide, execute e abra a coleção:

```bash
cargo run -- --collection examples/demo validate
cargo run -- --collection examples/demo run --env dev
npm run desktop:dev -- -- --collection examples/demo
```

Para exercitar o segredo referenciado em um shell POSIX:

```bash
REQLIVO_DEMO_TOKEN=valor-sintetico \
  cargo run -- --collection examples/demo run --env seguro
```

O segredo resolvido é mascarado como `••••••`/`<segredo>`. A interface usa IPC Tauri; o antigo comando `serve` foi removido.

## ⌨️ CLI

Use `reqlivo` após disponibilizar o binário no `PATH`, ou `cargo run --` durante o desenvolvimento. `--collection <diretório>` seleciona a coleção; `--json` emite saída estruturada nos comandos que a oferecem.

| Comando | Uso |
|---|---|
| `init` | Criar uma coleção local. |
| `run` | Executar com `--env`, `--tag`, `--request`, `--folder` e relatório em `--output`. |
| `send <request-id>` | Enviar uma requisição salva, com ambiente opcional. |
| `requests` | Listar requisições na ordem de execução. |
| `validate` | Validar arquivos e compatibilidade. |
| `import <formato> <origem>` | Importar `curl`, `postman`, `openapi` ou `opencollection`. |
| `export <formato>` | Exportar `curl`, `postman`, `opencollection` ou `project`. |
| `env list` / `env show <nome>` | Inspecionar ambientes sem revelar segredos. |
| `history` | Consultar o histórico local. |
| `migration inspect` | Preparar um plano sem alterar os arquivos da coleção. |
| `migration apply <plan-id>` | Aplicar um plano confirmado, com backup e hashes. |
| `migration rollback <backup-id>` | Reverter uma migração sem edições posteriores. |
| `migration list` | Listar planos, aplicações e rollbacks. |
| `mcp` | Iniciar o servidor MCP via stdio. |

```bash
# Listar e executar por tag
cargo run -- --collection examples/demo requests
cargo run -- --collection examples/demo run --env dev --tag smoke --json
cargo run -- --collection examples/demo send req_4a2b3c4d5e6f7081 --env dev

# Trazer requisições existentes
cargo run -- --collection minha-api import curl "curl -X POST http://127.0.0.1:18080/echo -d '{\"ok\":true}'"
cargo run -- --collection minha-api import postman ./collection.json
cargo run -- --collection minha-api import openapi ./openapi.yaml

# Exportar com sanitização padrão; o destino do projeto não pode existir
cargo run -- --collection examples/demo export curl req_4a2b3c4d5e6f7081 --output /tmp/echo.sh
cargo run -- --collection examples/demo export project --output /tmp/demo-copia

# Inspecionar, aplicar e reverter uma migração
cargo run -- --collection minha-api migration inspect
cargo run -- --collection minha-api migration apply <plan-id> --revision <revisao>
cargo run -- --collection minha-api migration rollback <backup-id> --revision <revisao>
```

`run` retorna `0` quando não há falhas, erros ou cancelamentos; caso contrário, `1`. `validate` retorna `1` ao encontrar problemas ou arquivos não suportados. Exportações podem normalizar comentários. Consulte o [guia de uso](docs/uso.md) para detalhes.

## 🖥️ Interface Desktop

A árvore de coleções fica à esquerda; o editor reúne parâmetros, headers, corpo, autenticação, scripts e asserções. O painel de resposta mostra a prévia incremental, corpo bruto, headers, testes e logs.

Na mesma janela, gerencie ambientes e segredos, execute o runner, importe/exporte e valide a coleção. Estados de rascunho, avisos de alteração externa, lixeira com escolha de destino e recuperação de migrações ajudam a retomar o trabalho com contexto.

| Atalho | Ação |
|---|---|
| `Ctrl/Cmd+S` | Salvar requisição. |
| `Ctrl/Cmd+Enter` | Enviar requisição. |
| `Ctrl/Cmd+K` | Filtrar a árvore. |
| `Alt+N` / `Alt+F` | Criar requisição / pasta. |
| `Alt+R` | Abrir o runner. |
| `↑` / `↓`, `Home` / `End` | Navegar na árvore. |
| `←` / `→` | Recolher / expandir pastas. |
| `?` | Abrir ajuda e atalhos. |

## 🤖 Servidor MCP

Conecte uma coleção ao Claude Desktop, Cursor ou outro host MCP com transporte stdio. São **10 tools** para inspecionar, criar, atualizar, excluir, enviar, executar e validar; **4 resources** para manifesto, árvore, ambientes e histórico; e os prompts `inspect_collection` e `debug_request`.

Após compilar e criar a coleção, adapte este objeto à configuração MCP do seu host:

```json
{
  "mcpServers": {
    "reqlivo": {
      "command": "/caminho/absoluto/reqlivo/target/release/reqlivo",
      "args": ["--collection", "/caminho/absoluto/minha-api", "mcp"]
    }
  }
}
```

Substitua os caminhos pelos locais reais; no Windows, use o executável `.exe` e escape barras invertidas no JSON. O host inicia `reqlivo --collection <diretório> mcp` diretamente, sem shell intermediário. A comunicação usa **JSON-RPC 2.0 sobre stdin/stdout**, sem abrir porta HTTP. Configurar a integração não executa requisições: envios e alterações acontecem quando o host chama as tools correspondentes.

No Cursor, use o arquivo `mcp.json` e acrescente `"type": "stdio"` ao objeto `reqlivo`, conforme a [configuração oficial de servidores MCP](https://cursor.com/docs/mcp).

O [documento de MCP e transporte](docs/mcp-e-transporte-avancado.md) registra contratos e o [plano de aceite](docs/proxima-release/mcp-e-transporte-avancado.md) registra cenários; ambos distinguem propostas e pendências de validação.

## 🔒 Segurança

- **Execução local:** a UI acessa o núcleo por IPC Tauri e as APIs de destino são chamadas pelo Rust. `REQLIVO_OFFLINE=1` ou a configuração da coleção bloqueiam destinos externos, inclusive em redirecionamentos.
- **Segredos por referência:** use `provider: env` ou `provider: file`. Valores resolvidos são mascarados nas saídas conhecidas; exportações padrão omitem credenciais literais sensíveis e variáveis marcadas como segredo. `provider: system` ainda não está implementado.
- **Arquivos sob seu controle:** rascunhos são texto local sem criptografia e podem conter credenciais literais digitadas; no Unix, usam permissão `0600`. Prefira referências a segredos e mantenha arquivos sensíveis fora do Git.
- **Transporte configurável:** TLS/mTLS e proxies atendem ambientes privados. `insecure_skip_verify` desativa a verificação do certificado do servidor; reserve essa opção a testes controlados.

## 🧩 Estrutura do Código

| Caminho | Responsabilidade |
|---|---|
| `src/model.rs` | Modelo canônico OpenCollection e extensões Reqlivo. |
| `src/store.rs` | Persistência, árvore, revisões, ambientes e delegação da lixeira. |
| `src/persist.rs` | Hashes, escrita atômica, permissões, caminhos seguros e lock entre processos. |
| `src/drafts.rs` | Rascunhos versionados, gerações, órfãos e adoção. |
| `src/trash.rs` | Lixeira, restauração, reconciliação e entradas legadas. |
| `src/migration.rs` | Planos, inspeção, aplicação, rollback e recuperação. |
| `src/variables.rs`, `src/auth.rs` | Variáveis, segredos, autenticação efetiva e herança. |
| `src/body.rs`, `src/transport.rs` | Preparação de requisições, HTTP, limites, TLS, proxies, redirects e offline. |
| `src/scripts.rs`, `src/assertions.rs` | Sandbox QuickJS, `rq.*`, `test`/`expect` e asserções declarativas. |
| `src/runner.rs`, `src/redact.rs`, `src/log.rs` | Execução, relatórios, hash, mascaramento e histórico. |
| `src/import_export.rs` | Conversões de formatos e exportação do projeto. |
| `src/mcp.rs` | Servidor MCP, tools, resources e prompts. |
| `src/server.rs`, `src/desktop.rs` | Operações do núcleo com roteamento em memória, sem listener, e adaptador IPC testável sem WebView. |
| `src-tauri/` | Janela, diálogos, estado e instaladores Tauri 2. |
| `src/main.rs` | CLI, relatórios e códigos de saída. |
| `src/assets/` | HTML, CSS e JavaScript da interface. |
| `tests/integration.rs`, `tests/desktop.rs` | Testes com HTTP sintético e contratos desktop. |

## 📚 Documentação

| Guia | Conteúdo |
|---|---|
| [Índice da documentação](docs/index.md) | Visão geral e caminhos para começar. |
| [Desktop e releases](docs/desktop.md) | Pré-requisitos, desenvolvimento e empacotamento. |
| [Uso da CLI e da interface](docs/uso.md) | Comandos, ambientes e fluxos de trabalho. |
| [Formato da coleção](docs/formato.md) | YAML, variáveis, autenticação, scripts e segredos. |
| [MCP e transporte avançado](docs/mcp-e-transporte-avancado.md) | Contratos de integração e escopo de validação. |
| [Escopo do MVP](docs/mvp.md) | Funcionalidades e critérios de aceite. |
| [Limitações](docs/limitacoes.md) | Compatibilidade, lacunas e próximos passos. |
| [Tecnologias e referências](docs/tecnologias.md) | Stack e documentação oficial consultada. |
| [Notas da 0.4.0](docs/release-0.4.0.md) e [0.3.0](docs/release-0.3.0.md) | Histórico de entregas e validações. |
| [Validação da 0.3.0](docs/proxima-release/resultado-validacao.md) | Cenários executados e pendências por critério. |

## 🤝 Contribuir

Encontrou um problema ou quer melhorar o Reqlivo? Abra uma [issue](https://github.com/Andre-Ricardo/reqlivo/issues) ou envie um pull request com escopo claro, dados sintéticos e instruções para verificar a mudança. Siga o [guia de contribuição](CONTRIBUTING.md) e execute `cargo fmt --all -- --check` e `cargo test --locked` antes de enviar alterações de código.

## Licença

[MIT](LICENSE). Use, modifique e distribua, inclusive comercialmente, mantendo o aviso de copyright e a licença.
