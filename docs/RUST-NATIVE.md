# Neural desktop em Rust

A referência de comportamento é a V2 do commit 939b71d. O código em native usa egui e eframe diretamente sobre uma janela do Windows. O aplicativo incorpora a configuração padrão e SQLite. Agy, Codex e Claude permanecem integrações externas com as assinaturas locais.

## Como validar

Na pasta native, execute `cargo test --locked` para testes isolados. Com o Python de desenvolvimento instalado, `cargo test --locked -- --include-ignored` compara as decisões com a V2 e troca eventos em um banco temporário criado pelo core original. O executável dispensa o Python. Use `cargo run -- --smoke` para verificar a inicialização e o estado de login das três CLIs sem solicitar tarefas.

## Critérios de paridade

| Área | Evidência inicial | Falta para substituir a V2 |
|---|---|---|
| Desktop | Janela nativa, boas-vindas, relevo estático, projetos recentes, diagnóstico assíncrono e abertura do login das CLIs | Validar login interativo, menus, temas, idiomas, atalhos e acessibilidade |
| Roteamento | Comparação de 31.104 cenários de seleção e justificativa, regras de reserva | Leituras reais de saldo, cooldown, reservas concorrentes e painel |
| Armazenamento | Leitura e gravação de eventos SQLite v1 e reabertura da conversa por pasta testadas em perfil temporário | Cópia validada dos perfis, backup, importação antiga, fila, retomada e anexos |
| Agentes | Diagnóstico das três CLIs, streaming, cancelamento, seleção manual e automática, escalonamento e bloqueios simulados | Validar sessões e permissões com os binários reais, estratégias, integração paralela e verificação de testes |
| Terminal e MCP | Ações da conversa atual, com seis gravações da V2 verificadas | Terminal de todo o projeto, descoberta, seleção por projeto, aprovação, isolamento e telemetria |
| Brain | Relevo compartilhado com a Welcome | Rede e percurso, interação, animação, inspetor e fallback |
| Distribuição | Compilação de desenvolvimento para Windows x64 | Testes de regressão, inspeção visual, pacote release e verificação em perfil limpo |

A troca do aplicativo padrão depende de paridade comprovada. A prévia deve usar perfil próprio e importar somente cópias. A V2 precisa continuar disponível para comparação e retorno.


## Conversas da prévia Rust

A aplicação usa o perfil Neural Rust Preview em APPDATA. A pasta selecionada determina quais conversas aparecem na barra lateral. A aplicação reabre a última pasta quando a raiz ainda corresponde à escolhida. Para reabrir outra pasta, use Escolher projeto e Recentes. Remover exclui apenas a referência da lista. Os eventos da V2 são testados em uma pasta temporária. O histórico original permanece separado. A interface começa em Planejar. Permitir edições libera mudanças na pasta real. O painel de revisão usa árvores de um Git auxiliar, fora da pasta do projeto. Se o Git estiver indisponível, a tarefa continua e o aplicativo informa a indisponibilidade da revisão.

O teste de integração usa o simulador de CLI do projeto para validar passagem entre três agentes, pausa por limite, pergunta ao usuário e cancelamento. O teste de histórico envia uma tarefa simulada pelo controlador da conversa, fecha o banco, reabre a pasta e verifica a sequência de eventos e o isolamento de outra pasta. A captura da tela de boas-vindas pode ser salva em PNG definindo NEURAL_SMOKE_SCREENSHOT com o caminho do arquivo ao executar o modo --smoke. Use NEURAL_SMOKE_WORKSPACE apenas com uma pasta de teste vazia para capturar a área de conversa.

## Revisão e desfazer

Cada tarefa usa um bloqueio por pasta no perfil. A interface lê o diff do arquivo selecionado em segundo plano, registra a decisão de manter e pede confirmação antes de desfazer o conjunto. Arquivos ignorados pelo Git ficam fora das capturas. Alterações manuais durante a execução também podem aparecer na revisão. Depois da captura final, divergências de conteúdo impedem a restauração daquele arquivo. Links e junções não são seguidos na restauração.

Os testes cobrem o índice real do projeto, arquivos novos, removidos e binários, edições posteriores, repetições e conflitos de revisão. Uma CLI simulada escreve um arquivo em um projeto temporário e o teste confirma a restauração do conteúdo anterior.
