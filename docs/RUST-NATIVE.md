# Neural desktop em Rust

A referência de comportamento é a V2 do commit 939b71d. O código em native usa egui e eframe diretamente sobre uma janela do Windows. O aplicativo incorpora a configuração padrão e SQLite. Agy, Codex e Claude permanecem integrações externas com as assinaturas locais.

## Como validar

Na pasta native, execute `cargo test --locked` para testes isolados. Com o Python de desenvolvimento instalado, `cargo test --locked -- --include-ignored` compara as decisões com a V2 e troca eventos em um banco temporário criado pelo core original. O executável dispensa o Python. Use `cargo run -- --smoke` para verificar a inicialização e o estado de login das três CLIs sem solicitar tarefas.

## Critérios de paridade

| Área | Evidência inicial | Falta para substituir a V2 |
|---|---|---|
| Desktop | Janela nativa, boas-vindas, relevo estático, seletor de pasta e diagnóstico assíncrono | Login, projetos persistentes, conversas, menus, temas, idiomas, atalhos e acessibilidade |
| Roteamento | Comparação de 31.104 cenários de seleção e justificativa, regras de reserva | Leituras reais de saldo, cooldown, reservas concorrentes e painel |
| Armazenamento | Leitura e gravação bidirecional de eventos SQLite v1 testadas em perfil temporário | Cópia validada dos perfis, backup, importação antiga, fila, retomada e anexos |
| Agentes | Diagnóstico, ambiente de assinatura, timeout e cancelamento de processos | Streaming, sessões, permissões, classificação, estratégias, integração paralela e revisão |
| Terminal e MCP | Contratos de referência em tests | Descoberta, seleção por projeto, aprovação, isolamento e telemetria |
| Brain | Relevo compartilhado com a Welcome | Rede e percurso, interação, animação, inspetor e fallback |
| Distribuição | Compilação de desenvolvimento para Windows x64 | Testes de regressão, inspeção visual, pacote release e verificação em perfil limpo |

A troca do aplicativo padrão depende de paridade comprovada. A prévia deve usar perfil próprio e importar somente cópias. A V2 precisa continuar disponível para comparação e retorno.
