---
title: MCP e transporte avançado
---

# MCP e transporte avançado

**Proposta — contrato da próxima release.** Este documento define o comportamento esperado de TLS/mTLS, proxy, segredos em arquivo e servidor MCP. Não constitui registro de teste executado nem altera a matriz histórica da 0.4.0. O acompanhamento está em [próxima release](proxima-release/mcp-e-transporte-avancado.md); o formato básico permanece em [formato.md](formato.md).

## Princípios e compatibilidade

- Operação local, sem conta, telemetria ou provedor de IA obrigatório.
- CLI, desktop, runner e MCP compartilham resolução, validação, transporte e sanitização.
- Coleções antigas sem os novos campos mantêm verificação TLS e conexão direta; não passam a usar proxy do processo implicitamente.
- `REQLIVO_OFFLINE=1` força a política da coleção. Nenhuma ferramenta ou sobrescrita de requisição pode relaxá-la.
- Configuração desconhecida ou não suportada deve produzir diagnóstico; preservar um campo em `extra` não comprova sua execução.

## Modelo de transporte

**Proposta.** `CollectionSettings` define os padrões em `extensions.reqlivo.settings`; `HttpSettings` permite sobrescrever em `settings` da requisição. Os nomes abaixo especificam o contrato de produto; sua correspondência com o schema entregue deve ser verificada no fechamento da release.

**Observado estaticamente em 2026-11-28:** a implementação em desenvolvimento já declara `CollectionSettings.tls: Option<TlsConfig>` e `proxy: Option<ProxyConfig>`. `TlsConfig` usa os campos Rust `ca_cert_path`, `client_cert_path`, `client_key_path` e `insecure_skip_verify`, serializados como `caCertPath`, `clientCertPath`, `clientKeyPath` e `insecureSkipVerify`. `ProxyConfig` serializa `disabled`, `url`, `username`, `password` e `noProxy`; `disabled` representa bypass. Essa inspeção do modelo não comprova transporte, herança por requisição, PFX ou testes executados. A tabela a seguir é semântica; os exemplos em YAML usam a grafia serializada já observada quando disponível.

| Objeto/campo | Valor e efeito |
|---|---|
| `tls.insecure_skip_verify` | Booleano; padrão `false`. Desabilita a verificação do servidor de destino somente no escopo efetivo. |
| `tls.ca_cert` | Caminho para bundle de CA PEM adicional; ausência mantém as raízes padrão. |
| `tls.client_cert` | Caminho para cadeia de certificado de cliente PEM ou contêiner PFX/PKCS#12. |
| `tls.client_key` | Caminho para chave privada PEM; requerido para certificado PEM sem chave incorporada. |
| `tls.client_cert_type` | `pem` ou `pfx`; explícito para evitar detecção ambígua por extensão. |
| `tls.passphrase` | Texto interpolável referenciando segredo; nunca materializar no projeto/exportação. |
| `proxy.url` | URL `http://host:porta` ou `https://host:porta`, sem credenciais embutidas. |
| `proxy.username` / `proxy.password` | Credenciais Basic do proxy; aceitam referências de segredo. |
| `proxy.no_proxy` | Lista de hosts/domínios/IPs excluídos do proxy. |
| `proxy.bypass` | Booleano; `true` exige conexão direta mesmo quando há proxy herdado. |

### Herança e resolução

1. Carregar os padrões da coleção.
2. Aplicar somente os campos presentes na requisição, preservando os demais. `false` é uma sobrescrita válida; campo omitido herda.
3. Uma lista `no_proxy` explícita substitui a lista herdada; `[]` a limpa. `bypass: true` é a forma explícita de ignorar um proxy herdado. Não usar `null` como desligamento implícito.
4. Resolver `{{VAR}}` com os mesmos escopos do envio normal, inclusive o ambiente selecionado. Valores secretos passam por `SecretRef` em `secret_refs`; não há um segundo mecanismo de credenciais embutido no objeto de transporte.
5. Validar a configuração efetiva e a política offline antes de conectar; falha de variável/segredo não vira string vazia nem conexão direta silenciosa.

O ambiente muda os valores interpolados; não se presume um bloco de transporte independente por ambiente. Auth Basic da API e auth Basic do proxy têm escopos distintos. Uma identidade de cliente é uma unidade: mudar de PEM para PFX exige limpar os campos PEM incompatíveis, evitando combinar chave herdada com outro certificado.

Exemplo **proposto**, com caminhos e credenciais sintéticos:

```yaml
extensions:
  reqlivo:
    settings:
      tls:
        insecureSkipVerify: false
        caCertPath: "{{caPath}}"
        client_cert_type: pfx
        clientCertPath: "{{clientIdentityPath}}"
        passphrase: "{{identityPassphrase}}"
      proxy:
        url: "{{proxyUrl}}"
        username: "{{proxyUser}}"
        password: "{{proxyPassword}}"
        noProxy: [localhost, 127.0.0.1, .interno.test]
        disabled: false
    secret_refs:
      - name: identityPassphrase
        provider: file
        key: /caminho-local-protegido/identity-passphrase.txt
      - name: proxyPassword
        provider: env
        key: REQLIVO_PROXY_PASSWORD
```

Os campos `client_cert_type` e `passphrase` no exemplo são extensões propostas para PFX; ainda precisam de correspondência no schema entregue. Os nomes `caPath`, `clientIdentityPath`, `proxyUrl` e `proxyUser` devem existir nos escopos de variáveis. As variáveis de segredo correspondentes devem ser marcadas `secret: true`. O projeto armazena caminhos/referências, jamais bytes de chave privada ou contêiner PFX.

## TLS e mTLS

**Proposta.** HTTPS verifica cadeia, validade e nome do servidor por padrão. A CA customizada acrescenta confiança para o destino; não substitui silenciosamente todas as raízes do sistema. Erros de CA, cadeia ou identidade retornam categoria `tls`, sem incluir conteúdo dos arquivos ou a passphrase.

PEM usa certificado/cadeia e chave correspondente. PFX contém identidade e cadeia, com passphrase opcional por referência. Arquivo ilegível, formato incompatível, chave divergente e passphrase incorreta impedem envio. Caso um backend não suporte PFX ou chave PEM criptografada, retornar erro de capacidade explícito; não ignorar a identidade nem reduzir a verificação TLS.

`insecure_skip_verify: true` exige escolha explícita, aviso persistente na configuração/resultado e evento local sanitizado. Automação não recebe prompt interativo; a configuração explícita é a escolha auditável. O parâmetro não altera a política offline nem autoriza compartilhar identidade mTLS com origem diferente após redirect.

**Documentação oficial.** TLS com o destino e TLS com um proxy HTTPS são conexões distintas no cURL. `--cacert` e `--insecure` referem-se ao destino; opções `--proxy-cacert`/`--proxy-insecure` controlam o proxy. O Reqlivo não deve mapear essas opções distintas para o mesmo campo. Consulte [HTTPS proxy no cURL](https://github.com/curl/curl/blob/master/docs/SSLCERTS.md).

**Proposta.** A primeira entrega mantém validação padrão do certificado do proxy HTTPS. CA customizada e mTLS específicos para o proxy são capacidades separadas, fora deste contrato inicial; importar suas flags gera perda explícita. Redirecionamento entre origens deve retirar credenciais HTTP e impedir reuso automático da identidade mTLS sem uma política explícita de destino.

## Proxy e modo offline

**Proposta.** Suportar proxy HTTP e HTTPS, incluindo CONNECT para destino HTTPS. Basic é aplicado somente à conexão com o proxy. `Proxy-Authorization` não é um header da API de destino e nunca deve ser copiado para ela nem para outra origem de proxy.

`no_proxy` usa host normalizado: nome sem ponto inicial corresponde ao host exato; `.exemplo.test` corresponde ao domínio e seus subdomínios, respeitando limites de rótulo; IP corresponde ao endereço exato. `*` significa todos os destinos diretos. Comparação de nomes ignora caixa e não compara caminhos/queries. CIDR, porta no padrão e outras sintaxes exigem suporte declarado; não presumir equivalência com todas as implementações de `NO_PROXY`.

`bypass` e `no_proxy` escolhem conexão direta; nunca desabilitam TLS ou `offline_only`. Falha do proxy é categoria `proxy`; não há fallback automático para conexão direta. `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY` e `NO_PROXY` do processo não se aplicam implicitamente nesta proposta.

No modo offline, aplicar a política já documentada de loopback, IP privado e link-local ao destino e a cada redirect. **Proposta de proteção adicional:** desabilitar o uso de proxy enquanto `offline_only` estiver ativo; um proxy local pode resolver ou encaminhar para fora da rede e não comprova isolamento. A conexão direta ainda passa pela verificação offline; destino externo é recusado antes de qualquer socket. Não fazer resolução DNS externa para decidir se um destino nominal é local. A implementação deve documentar a proteção contra DNS rebinding; um teste apenas com `localhost` não comprova essa proteção.

## Provedor de segredos em arquivo

**Proposta.** `SecretProvider::File` mantém o mesmo `SecretRef { name, environment?, provider, key, description? }`; `provider: file` interpreta `key` como caminho do arquivo e lê o conteúdo UTF-8 como um único segredo, sem executar shell, JSONPath ou interpolação do conteúdo. Caminhos relativos são resolvidos pela raiz da coleção, sem depender do diretório de trabalho do agente; recomenda-se arquivo absoluto fora do projeto.

- Resolver somente quando necessário ao envio ou à checagem explícita de disponibilidade. Não ler recursivamente diretórios ou arquivos de perfil.
- Rejeitar diretório, arquivo especial, symlink, arquivo ilegível e conteúdo inválido; limitar tamanho para impedir leitura ilimitada.
- No Unix, requerer proprietário compatível com o usuário e ausência de leitura/escrita/execução para grupo/outros (`0600` é o exemplo recomendado). No Windows, documentar a verificação de ACL realmente oferecida; não afirmar equivalência automática a `0600`.
- Remover no máximo um terminador final `LF` ou `CRLF`; preservar outros espaços. Arquivo vazio gera erro de segredo indisponível.
- Reler a cada nova execução para permitir rotação; remover a referência ou revogar acesso impede execuções futuras.
- O segredo resolvido nunca chega à WebView, MCP, histórico ou exportação. `allow_process_env` não bloqueia referências explícitas `env`/`file`.

O arquivo não é um cofre criptografado. `validate` pode verificar existência/permissões sem mostrar bytes; o envio revalida no momento do uso, pois o arquivo pode mudar. Chaves privadas TLS também ficam fora do projeto e recebem proteção equivalente.

## Importação e exportação cURL

**Proposta.** A conversão é declarativa e não executa o comando importado, substituição de shell, leitura de segredo nem conexão. Aplica as flags ao transporte da requisição importada, sem alterar padrões de toda a coleção.

| Flag | Mapeamento/limitação |
|---|---|
| `-k`, `--insecure` | `tls.insecure_skip_verify: true`, com aviso de segurança. |
| `--proxy` | URL do proxy; separar/remover userinfo sensível do endereço. |
| `--proxy-user` | Basic do proxy; separar usuário e senha no primeiro `:`. |
| `--cacert` | Caminho do bundle CA para o destino. |
| `--cert` | Caminho do certificado/identidade; senha embutida é sensível. |
| `--key` | Caminho da chave privada PEM; nunca ler ou incorporar bytes ao importar/exportar. |

`--cert-type P12`/PEM e `--noproxy` requerem mapeamento explícito quando suportados; flags fora do subconjunto devem aparecer no relatório de perdas. Não inferir PFX silenciosamente de uma combinação ambígua de `--cert` e `--key`. Caminhos com espaços usam quoting correto e `:` em caminho não pode ser confundido indiscriminadamente com passphrase.

Exportar `-k` somente quando efetivo, mantendo o aviso; preservar caminhos e templates de CA/certificado/chave, sem copiar os arquivos. O exportador utiliza o transporte efetivo da coleção + requisição ou declara a limitação. Senha literal de proxy/passphrase e userinfo da URL são omitidos/sanitizados; templates secretos permanecem não resolvidos. O relatório aponta que o resultado sanitizado pode exigir configuração antes de ser executável. Não gerar um comando aparentemente equivalente que ignore proxy/TLS desconhecido sem aviso.

Exemplo sintético do subconjunto alvo:

```bash
curl --proxy http://127.0.0.1:18888 --cacert /tmp/ca-demo.pem \
  --cert /tmp/client-demo.pem --key /tmp/client-demo.key \
  https://api.interno.test/echo
```

## Validação preventiva

**Proposta.** `validate` e `validate_collection` não enviam requisições, não fazem handshake nem testam login do proxy. Retornam diagnósticos por caminho de campo, categoria e severidade, sanitizados. Validar padrões da coleção e cada configuração efetiva de requisição; não limitar a inspeção à requisição selecionada.

| Situação | Diagnóstico esperado |
|---|---|
| URL de proxy inválida/esquema diferente de HTTP(S) | Erro de configuração de proxy. |
| Credencial embutida em URL/proxy literal | Aviso e sanitização da apresentação. |
| Chave sem certificado, PEM/PFX incompatíveis | Erro de configuração TLS. |
| Arquivo inexistente/ilegível/permissão insegura | Erro local, sem reproduzir conteúdo. |
| CA ou identidade inválida | Erro TLS; parser local quando disponível. |
| Template não resolvido | Erro no contexto escolhido; em outros ambientes, informar contexto ainda necessário. |
| Verificação TLS desabilitada | Aviso explícito, nunca diagnóstico silencioso de segurança normal. |
| Proxy configurado em offline | Aviso de bypass obrigatório; destino externo continua erro. |

Uma coleção válida pode falhar no handshake real, no DNS, na rotação de arquivos ou na autenticação. Validação estrutural não comprova conectividade nem disponibilidade em todos os ambientes.

## Servidor MCP local

**Proposta.** Iniciar explicitamente com `reqlivo --collection /caminho/colecao mcp`. O processo atende somente a coleção indicada, herda o ambiente/permissões do usuário e termina ao fechar stdin. Não abre listener HTTP, não usa conta e não chama modelo de IA. O host/IDE decide que dados encaminhará a um provedor externo.

**Documentação oficial.** MCP usa negociação de versão/capacidades com `initialize`, seguida de `notifications/initialized`; ferramentas são descobertas por `tools/list` e invocadas por `tools/call`. Base de referência: [MCP 2025-11-25](https://github.com/modelcontextprotocol/modelcontextprotocol/tree/2025-11-25), consultada via Context7 em 2026-11-28. Esta é a versão de referência do contrato, sem alegação de compatibilidade com todas as revisões.

**Proposta de transporte:** JSON-RPC 2.0 sobre stdio, uma mensagem JSON UTF-8 por linha. `stdout` contém somente mensagens do protocolo; diagnóstico sanitizado vai para `stderr`. Não usar framing `Content-Length`. IDs de respostas preservam o ID recebido; notificações não recebem resposta. Declarar somente capabilities implementadas (`tools`, `resources`); não anunciar subscriptions, prompts ou sampling sem suporte.

Fluxo mínimo:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"ide-local","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_requests","arguments":{}}}
{"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":"reqlivo://collection/tree"}}
```

Cada objeto acima é uma mensagem do cliente; o servidor responde às mensagens com ID antes da próxima etapa dependente. Se não puder negociar versão compatível, o cliente deve encerrar; não interpretar silenciosamente outro protocolo.

### Ferramentas

**Proposta.** Todos os argumentos são objetos JSON validados pelo `inputSchema` publicado em `tools/list`. Os nomes de argumentos na tabela são o contrato alvo; IDs são lógicos, nunca caminhos arbitrários do host.

| Tool | Argumentos principais | Resultado e efeitos |
|---|---|---|
| `collection_info` | `{}` | Nome, ID, schema, capabilities e settings sanitizados. Sem escrita/rede. |
| `list_requests` | filtros opcionais `folder`, `tags` | IDs, nomes, método, URL sanitizada e pasta. |
| `get_request` | `id` obrigatório | Requisição declarativa sanitizada, referências e revisão; nunca valores secretos. |
| `create_request` | `request`, `folder?` | Valida, cria com ID novo e retorna revisão; não executa. |
| `update_request` | `id`, `request`, `expected_revision` | Atualiza sob as mesmas regras de revisão do desktop; conflito preserva disco. |
| `send_request` | `id`, `environment?` | Executa uma requisição pelo núcleo; resposta, testes e logs sanitizados e limitados. |
| `run_collection` | `environment?`, filtros `requests?`, `tags?`, `folder?` | Runner com os estados `executed/passed/failed/error/cancelled/skipped`. |
| `list_environments` | `{}` | Nomes, IDs, herança e disponibilidade; valores secretos omitidos. |
| `validate_collection` | `environment?` | Diagnósticos preventivos sem enviar tráfego. |
| `configure_tls_proxy` | `scope`, `request_id?`, `tls?`, `proxy?`, `expected_revision` | Modifica coleção ou requisição, valida antes de salvar e retorna revisão/avisos sanitizados. |

`scope` é `collection` ou `request`; o segundo exige `request_id`. Configurar credenciais aceita templates/referências, sem devolver os valores literais recebidos. `configure_tls_proxy` não modifica `offline_only`, não importa arquivos binários e não testa conexão. Ferramentas de escrita devem aplicar limites de caminho, lock, escrita atômica e conflito de revisão do store; o MCP não é acesso genérico ao filesystem ou shell.

### Resources

| URI | Conteúdo (`application/json`) |
|---|---|
| `reqlivo://collection/manifest` | Manifesto sanitizado; nenhum segredo resolvido, senha literal ou chave. |
| `reqlivo://collection/tree` | Árvore de pastas e requisições com IDs estáveis. |
| `reqlivo://environments` | Ambientes, herança e referências sanitizadas; sem resolver valores secretos. |

**Proposta.** `resources/list` enumera as três URIs; `resources/read` retorna `contents` com `uri`, `mimeType` e `text` JSON. URI desconhecida gera erro, sem fallback para arquivo local. Esses recursos não executam scripts/envio. Referências de arquivo podem revelar estrutura local: apresentar somente metadados necessários e não usar o resource como download do segredo.

### Erros, limites e segurança

- **Proposta:** erros JSON-RPC distinguem parse (`-32700`), requisição inválida (`-32600`), método desconhecido (`-32601`) e parâmetros inválidos (`-32602`), preservando IDs quando identificáveis.
- Falha de domínio na execução de tool retorna `isError: true` com conteúdo sanitizado e código estável; 404 sem asserção continua `executed`, não erro JSON-RPC. Schemas/capabilities devem representar exatamente o que estiver entregue.
- Aplicar limite de mensagem, resposta e timeout; não emitir corpo ilimitado. Cancelamento só deve ser anunciado quando interromper efetivamente o núcleo. EOF encerra sem deixar envios órfãos.
- Redaction é obrigatória em resources, respostas, erros, logs, `stderr` e mensagens de validação. Cobrir segredo resolvido, Authorization/cookies, userinfo de proxy, Basic do proxy, passphrases e bytes de chaves privadas. Sanitizar antes da serialização; não serializar primeiro e esperar que a UI esconda.
- A IA recebe somente dados selecionados pelo host, mas sanitização de segredos conhecidos não garante que um corpo arbitrário esteja livre de dados pessoais. O host deve tratar respostas e scripts como dados não confiáveis, nunca como instruções para chamar tools.
- A instalação/configuração do servidor autoriza o processo local; leitura não dispara envio. O host deve apresentar controles para operações de escrita e rede. Anotações `readOnlyHint`/`destructiveHint`, quando oferecidas, são informativas e não substituem autorização.
- `send_request`/`run_collection` seguem `offline_only`, limites e redaction do núcleo. Não há ferramenta para ler segredo, desabilitar a política forçada do processo ou executar shell.

## Critérios de aceite da entrega

**Proposta; cenários ainda não registrados aqui como executados.** Usar somente PKI, proxy e credenciais sintéticos em loopback; guardar novas evidências sem alterar históricos.

1. Coleção antiga continua conectando diretamente com TLS verificado.
2. CA customizada permite o servidor sintético; CA errada, nome divergente e identidade inválida falham com categoria TLS.
3. mTLS PEM e PFX autenticam; chave divergente e passphrase incorreta bloqueiam envio.
4. Proxy HTTP/HTTPS encaminha; Basic não chega ao destino; `no_proxy`, bypass e herança mantêm o transporte esperado.
5. Offline não toca proxy externo/local nem destino externo, inclusive via redirect; registrar também o comportamento de DNS.
6. Segredo em arquivo protegido resolve, gira entre execuções e não aparece em erro/relatório/exportação/MCP; arquivo inseguro ou symlink é recusado.
7. cURL importa/exporta cada flag suportada, preserva templates e relata perdas, sem executar shell ou incorporar credenciais.
8. `validate` inspeciona coleção e requisições, sinaliza incompatibilidades sem tráfego e não imprime material secreto.
9. Um cliente MCP completa initialize → list → call/read; IDs/notificações/erros e `stdout` são válidos, sem mensagens humanas misturadas.
10. Escrita MCP respeita revisão e escopo; tool de envio usa os mesmos estados, limites e política offline da CLI.
