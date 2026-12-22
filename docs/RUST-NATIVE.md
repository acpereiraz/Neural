# Neural desktop em Rust

A referência de comportamento é a V2 do commit 939b71d. O código em native usa egui e eframe diretamente sobre uma janela do Windows. O aplicativo incorpora a configuração padrão e SQLite. Agy, Codex e Claude permanecem integrações externas com as assinaturas locais.

## Como validar

Na pasta native, execute `cargo test --locked` para testes isolados. Com o Python de desenvolvimento instalado, `cargo test --locked -- --include-ignored` compara as decisões com a V2 e troca eventos em um banco temporário criado pelo core original. O executável dispensa o Python. Use `cargo run -- --smoke` para verificar a inicialização e o estado de login das três CLIs sem solicitar tarefas.

## Critérios de paridade

| Área | Evidência inicial | Falta para substituir a V2 |
|---|---|---|
| Desktop | Janela nativa, boas-vindas, relevo estático, projetos recentes, diagnóstico assíncrono e abertura do login das CLIs | Validar login interativo, menus, temas, idiomas, atalhos e acessibilidade |
| Roteamento | Comparação de 31.104 cenários de seleção e justificativa, consulta real dos três saldos, painel e reservas por tentativa | Validar concorrência entre planos, persistência de pausas e retomada |
| Armazenamento | Leitura e gravação de eventos SQLite v1 e reabertura da conversa por pasta testadas em perfil temporário | Cópia validada dos perfis, backup, importação antiga, fila, retomada e anexos |
| Agentes | Diagnóstico das três CLIs, streaming, cancelamento, seleção manual e automática, escalonamento e bloqueios simulados | Validar sessões e permissões com os binários reais, estratégias, integração paralela e verificação de testes |
| Terminal e MCP | Ações da conversa atual, com seis gravações da V2 verificadas | Terminal de todo o projeto, descoberta, seleção por projeto, aprovação, isolamento e telemetria |
| Brain | Malha nativa, percurso, rede completa, lista, rotação, zoom e inspetor com tentativas e revisão | Validar planos paralelos ao vivo, medir desempenho e conferir escalas de tela |
| Distribuição | Compilação de desenvolvimento para Windows x64 | Testes de regressão, inspeção visual, pacote release e verificação em perfil limpo |

A troca do aplicativo padrão depende de paridade comprovada. A prévia deve usar perfil próprio e importar somente cópias. A V2 precisa continuar disponível para comparação e retorno.


## Conversas da prévia Rust

A aplicação usa o perfil Neural Rust Preview em APPDATA. A pasta selecionada determina quais conversas aparecem na barra lateral. A aplicação reabre a última pasta quando a raiz ainda corresponde à escolhida. Para reabrir outra pasta, use Escolher projeto e Recentes. Remover exclui apenas a referência da lista. Os eventos da V2 são testados em uma pasta temporária. O histórico original permanece separado. A interface começa em Planejar. Permitir edições libera mudanças na pasta real. O painel de revisão usa árvores de um Git auxiliar, fora da pasta do projeto. Se o Git estiver indisponível, a tarefa continua e o aplicativo informa a indisponibilidade da revisão.

O teste de integração usa o simulador de CLI do projeto para validar passagem entre três agentes, pausa por limite, pergunta ao usuário e cancelamento. O teste de histórico envia uma tarefa simulada pelo controlador da conversa, fecha o banco, reabre a pasta e verifica a sequência de eventos e o isolamento de outra pasta. A captura da tela de boas-vindas pode ser salva em PNG definindo NEURAL_SMOKE_SCREENSHOT com o caminho do arquivo ao executar o modo --smoke. Use NEURAL_SMOKE_WORKSPACE apenas com uma pasta de teste vazia para capturar a área de conversa.

## Revisão e desfazer

Cada tarefa usa um bloqueio por pasta no perfil. A interface lê o diff do arquivo selecionado em segundo plano, registra a decisão de manter e pede confirmação antes de desfazer o conjunto. Arquivos ignorados pelo Git ficam fora das capturas. Alterações manuais durante a execução também podem aparecer na revisão. Depois da captura final, divergências de conteúdo impedem a restauração daquele arquivo. Links e junções não são seguidos na restauração.

Os testes cobrem o índice real do projeto, arquivos novos, removidos e binários, edições posteriores, repetições e conflitos de revisão. Uma CLI simulada escreve um arquivo em um projeto temporário e o teste confirma a restauração do conteúdo anterior.

## Brain nativo

A câmera projeta o relevo da V2 em perspectiva. A malha usa 120 por 72 vértices. As linhas usam uma textura com suavização nas bordas. A visualização completa mostra o orquestrador e os nove agentes. Na execução atual, os círculos vazios indicam os agentes disponíveis. Os dados vêm dos eventos do motor e do histórico SQLite. Cada ramo de um plano começa no orquestrador ou nas etapas das quais depende.

Clique em um nome ou nó para escolher um agente. Arraste para girar e use a roda do mouse para ampliar. Um clique duplo restaura o enquadramento. As setas esquerda e direita alternam agentes e Esc retorna à conversa. O inspetor exibe as tentativas, a etapa anterior, as ações, o consumo e a verificação quando há dados. O indicador usa um ponto e o nome do estado. A opção Reduzir movimento interrompe as animações. A visualização em lista também aparece automaticamente quando o gráfico tem menos de 430 por 300 pontos disponíveis.

Para conferir a renderização, o modo --smoke aceita NEURAL_SMOKE_WORKSPACE com uma pasta temporária que contenha project e profile. O perfil pode ter um histórico de teste criado pela V2 para essa pasta. Defina NEURAL_SMOKE_BRAIN como all ou current e NEURAL_SMOKE_SCREENSHOT como um caminho PNG. O teste abre a conversa mais recente desse perfil e consulta o estado das CLIs sem enviar tarefas.
## Planos e roteamento

Na pasta native, execute `cargo build --locked --bins` para gerar `neural.exe` e `neural-probe.exe`. Mantenha os dois na mesma pasta. O auxiliar Rust precisa do subsistema de console do Windows para consultar Claude em uma sessão privada. O aplicativo gráfico cria esse processo sem janela, limita a consulta a 18 segundos e não altera o arquivo de configurações do usuário. O auxiliar usa uma StatusLine temporária e só envia Enter após reconhecer a descrição do comando local `/usage`. Uma solicitação de login ou confiança exige intervenção fora da consulta.

Use `target/debug/neural.exe --check-balances` para contar janelas das três CLIs sem imprimir o saldo nem enviar tarefas. No teste local, Agy retornou quatro janelas, Claude e Codex retornaram duas cada. Para conferir o painel em um projeto de teste, combine `NEURAL_SMOKE_BALANCES=1` com as opções de captura acima.

Agy usa `usage --json`. Codex consulta `account/rateLimits/read` via app-server. Ambos atualizam a cada minuto e deixam de orientar a distribuição após 150 segundos. Claude lê a cada cinco segundos o arquivo compatível com a V2 em `~/.neural/claude-limits.json`. O console atualiza a cada cinco minutos, com nova tentativa após 30 segundos em caso de falha e validade de 15 minutos. As renovações podem antecipar a consulta. As falhas mantêm a leitura anterior no detalhe. Uma janela já renovada deixa de orientar a rota.

O painel, a classificação e a seleção automática usam a mesma função de roteamento. A margem considera a janela mais restritiva aplicável ao modelo, a reserva mínima de cinco pontos percentuais e até 35 pontos adicionais proporcionais ao tempo restante. A atividade de cada nível também influencia a decisão. O painel separa essa cota dos tokens informados pelas chamadas locais em 24 horas. A contagem de chamadas verificadas exige correspondência entre a tentativa, a última verificação bem-sucedida e a conclusão da execução.
