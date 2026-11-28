---
title: Reqlivo
---

# Suas APIs. Seus arquivos.

O **Reqlivo** é um cliente de APIs open source que funciona localmente, sem criar conta. Organize requisições em arquivos, execute pela CLI ou pela interface desktop Tauri e acompanhe os resultados dos testes.

Inspirado no [Insomnia](https://insomnia.rest/) e no [Bruno](https://www.usebruno.com/). Projeto independente, sem afiliação com esses produtos.

> **Versão 0.5.0 publicada:** cliente local-first com persistência recuperável, resposta incremental, servidor MCP, TLS/mTLS, proxies e segredos por referência em ambiente ou arquivo. [Baixe a release](https://github.com/Andre-Ricardo/reqlivo/releases/tag/v0.5.0) e consulte as [limitações](limitacoes.md) para conhecer o escopo e as pendências de validação. Os guias de MCP e transporte também registram contratos e propostas; cenários planejados não equivalem a testes executados.

![Reqlivo no Linux, com árvore de coleção, editor de requisição e painel de resposta](assets/reqlivo-desktop-linux.png)

## Comece em poucos comandos

Instale uma versão estável recente do Rust (mínimo declarado: 1.85), clone e compile:

```bash
git clone https://github.com/Andre-Ricardo/reqlivo.git
cd reqlivo
cargo build --release --locked
./target/release/reqlivo --collection minha-api init --name "Minha API"
npm ci
npm run desktop:dev -- -- --collection minha-api
```

O aplicativo abre uma janela nativa. Consulte [desktop e releases](desktop.md) para os pré-requisitos e instaladores Linux/Windows. Node.js é usado apenas no desenvolvimento/build.

## Explore a documentação

| Guia | O que você encontra |
|---|---|
| [Uso](uso.md) | Instalação, interface, CLI, ambientes e execução. |
| [Formato da coleção](formato.md) | YAML, variáveis, autenticação, scripts e segredos. |
| [MCP e transporte avançado](mcp-e-transporte-avancado.md) | Contratos de integração com agentes, TLS/mTLS, proxies e escopo de validação. |
| [Escopo do MVP](mvp.md) | Funcionalidades implementadas e critérios de aceite. |
| [Notas da 0.4.0](release-0.4.0.md) | Resposta incremental, contratos, validação executada e limites. |
| [Notas da 0.3.0](release-0.3.0.md) | Funcionalidades entregues, migração, compatibilidade e limites. |
| [Validação da 0.3.0](proxima-release/resultado-validacao.md) | Cenários executados e pendências por critério. |
| [Limitações](limitacoes.md) | Compatibilidade, restrições e próximos passos. |
| [Tecnologias e referências](tecnologias.md) | Rust, Node.js, Tauri, bibliotecas e documentação oficial atual consultada com Context7. |

## Experimente a coleção de demonstração

Em um terminal, na raiz do projeto:

```bash
python3 examples/servidor_demo.py
```

Em outro:

```bash
cargo run -- --collection examples/demo run --env dev
npm run desktop:dev -- -- --collection examples/demo
```

A demonstração usa somente dados sintéticos e um servidor HTTP em loopback. O script registra requisições em `/tmp/reqlivo-demo.jsonl`; use `SYNTH_LOG` para escolher outro caminho cujo diretório já exista.

## Feito para trabalhar localmente

- Coleções em **OpenCollection 1.0.0**, com extensões do Reqlivo, prontas para versionar.
- HTTP com parâmetros, headers, vários tipos de corpo e autenticação Basic, Bearer ou API key.
- Prévia incremental de headers e corpo no envio interativo, com UTF-8 preservado entre blocos e resposta final autoritativa.
- Ambientes e variáveis com herança, scripts síncronos e asserções declarativas.
- Importação de cURL, Postman v2.1, OpenCollection e OpenAPI 2.0/3.x; exportação de cURL, Postman, OpenCollection e projeto sanitizado.
- Referências de segredos por variáveis do processo ou arquivo e mascaramento de valores conhecidos.
- Servidor MCP via stdio com 10 tools, 4 resources e 2 prompts para agentes e IDEs.
- Transporte com CA customizada, certificado de cliente PEM, proxy HTTP/HTTPS, autenticação Basic e bypass por requisição.
- Rascunhos protegidos, aviso de edição externa, lixeira restaurável e migração com rollback verificável.

## Participe

[Código-fonte e issues](https://github.com/Andre-Ricardo/reqlivo) · [Guia de contribuição](https://github.com/Andre-Ricardo/reqlivo/blob/main/CONTRIBUTING.md) · [Licença MIT](https://github.com/Andre-Ricardo/reqlivo/blob/main/LICENSE)

Envie suas contribuições por pull request. Alterações de outros colaboradores precisam da aprovação do mantenedor **@Andre-Ricardo**.
