# Neural desktop em Rust

A referência de comportamento é a V2 do commit 939b71d. O código em native usa egui e eframe diretamente sobre uma janela do Windows. O aplicativo incorpora a configuração padrão e SQLite. Agy, Codex e Claude permanecem integrações externas com as assinaturas locais.

## Como validar

Na pasta native, execute `cargo test --locked` para testes isolados. Com o Python de desenvolvimento instalado, `cargo test --locked -- --include-ignored` compara as decisões com a V2 e troca eventos em um banco temporário criado pelo core original. O executável dispensa o Python. Use `cargo run -- --smoke` para verificar a inicialização e o estado de login das três CLIs sem solicitar tarefas.

## Critérios de paridade

| Área | O que está pronto e testado | Limites conhecidos |
|---|---|---|
| Desktop | Boas-vindas, projetos recentes, login das CLIs, menus, atalhos, paleta de comandos, temas claro e escuro com contraste mínimo de 4,5 para 1, português, inglês e espanhol, configurações completas | Login interativo e leitor de tela não foram validados |
| Roteamento | Comparação de 31.104 cenários com a V2, consulta real dos três saldos, pausas persistentes e retirada manual da pausa | |
| Orquestração | Modelos de uma ou várias etapas, divisão em partes paralelas com cópias isoladas, integração, agente para conflitos, verificação com base anterior e retomada, com CLIs simuladas | Não houve execução com as CLIs reais, para não consumir as assinaturas |
| Armazenamento | Eventos SQLite v1, fila que sobrevive ao reinício, anexos, backup, restauração e importação da V2 a partir de cópia | |
| Terminal e MCP | Ações do projeto, descoberta, seleção por projeto, aprovação e teste de servidores | |
| Brain | Malha nativa, percurso, rede completa, lista, rotação, zoom e inspetor | Propostas paralelas de uma mesma etapa aparecem com a última tentativa de cada execução. O desempenho não foi medido |
| Linha de comando | `neural-cli` com as opções da V2 | |
| Distribuição | Pacote portátil Windows x64, aberto a partir de uma pasta limpa | Não há instalador nem assinatura digital |

A troca do aplicativo padrão depende de paridade comprovada. A prévia deve usar perfil próprio e importar somente cópias. A V2 precisa continuar disponível para comparação e retorno.


## Conversas da prévia Rust

A aplicação usa o perfil Neural Rust Preview em APPDATA. A pasta selecionada determina quais conversas aparecem na barra lateral. A aplicação reabre a última pasta quando a raiz ainda corresponde à escolhida. Para reabrir outra pasta, use Escolher projeto e Recentes. Remover exclui apenas a referência da lista. Os eventos da V2 são testados em uma pasta temporária. O histórico original permanece separado. A permissão inicial das conversas fica em Configurações, Execução. Permitir edições libera mudanças na pasta real. O painel de revisão usa árvores de um Git auxiliar, fora da pasta do projeto. Se o Git estiver indisponível, a tarefa continua e o aplicativo informa a indisponibilidade da revisão.

O teste de integração usa o simulador de CLI do projeto para validar passagem entre três agentes, pausa por limite, pergunta ao usuário e cancelamento. O teste de histórico envia uma tarefa simulada pelo controlador da conversa, fecha o banco, reabre a pasta e verifica a sequência de eventos e o isolamento de outra pasta. A captura da tela de boas-vindas pode ser salva em PNG definindo NEURAL_SMOKE_SCREENSHOT com o caminho do arquivo ao executar o modo --smoke. Use NEURAL_SMOKE_WORKSPACE apenas com uma pasta de teste vazia para capturar a área de conversa.

## Revisão e desfazer

Cada tarefa usa um bloqueio por pasta no perfil. A interface lê o diff do arquivo selecionado em segundo plano, registra a decisão de manter e pede confirmação antes de desfazer o conjunto. Arquivos ignorados pelo Git ficam fora das capturas. Alterações manuais durante a execução também podem aparecer na revisão. Depois da captura final, divergências de conteúdo impedem a restauração daquele arquivo. Links e junções não são seguidos na restauração.

Os testes cobrem o índice real do projeto, arquivos novos, removidos e binários, edições posteriores, repetições e conflitos de revisão. Uma CLI simulada escreve um arquivo em um projeto temporário e o teste confirma a restauração do conteúdo anterior.

## Brain nativo

A câmera projeta o relevo da V2 em perspectiva. A malha usa 120 por 72 vértices. As linhas usam uma textura com suavização nas bordas. A visualização completa mostra o orquestrador e os nove agentes. Na execução atual, os círculos vazios indicam os agentes disponíveis. Os dados vêm dos eventos do motor e do histórico SQLite. Cada ramo de um plano começa no orquestrador ou nas etapas das quais depende.

Clique em um nome ou nó para escolher um agente. Arraste para girar e use a roda do mouse para ampliar. Um clique duplo restaura o enquadramento. As setas esquerda e direita alternam agentes e Esc retorna à conversa. O inspetor exibe as tentativas, a etapa anterior, as ações, o consumo e a verificação quando há dados. O indicador usa um ponto e o nome do estado. A opção Reduzir movimento interrompe as animações. A visualização em lista também aparece automaticamente quando o gráfico tem menos de 430 por 300 pontos disponíveis.

Para conferir a renderização, o modo --smoke aceita NEURAL_SMOKE_WORKSPACE com uma pasta temporária que contenha project e profile. O perfil pode ter um histórico de teste criado pela V2 para essa pasta. Defina NEURAL_SMOKE_BRAIN como all ou current e NEURAL_SMOKE_SCREENSHOT como um caminho PNG. O teste abre a conversa mais recente desse perfil e consulta o estado das CLIs sem enviar tarefas.
## Planos e roteamento

Na pasta native, execute `cargo build --locked --bins` para gerar `neural.exe` e `neural-probe.exe`. Mantenha os dois na mesma pasta. O auxiliar Rust precisa do subsistema de console do Windows para consultar Claude em uma sessão privada. O aplicativo gráfico cria esse processo sem janela, limita a consulta a 18 segundos e não altera o arquivo de configurações do usuário. O auxiliar usa uma StatusLine temporária e só envia Enter após reconhecer a descrição do comando local `/usage`. A consulta abre em uma pasta em que você já confiou no Claude Code. Sem nenhuma, o Claude pede confiança e o saldo fica indisponível. Uma solicitação de login ou confiança exige intervenção fora da consulta.

Use `target/debug/neural.exe --check-balances` para contar janelas das três CLIs sem imprimir o saldo nem enviar tarefas. No teste local, Agy retornou quatro janelas, Claude e Codex retornaram duas cada. Para conferir o painel em um projeto de teste, combine `NEURAL_SMOKE_BALANCES=1` com as opções de captura acima.

Agy usa `usage --json`. Codex consulta `account/rateLimits/read` via app-server. Ambos atualizam a cada minuto e deixam de orientar a distribuição após 150 segundos. Claude lê a cada cinco segundos o arquivo compatível com a V2 em `~/.neural/claude-limits.json`. O console atualiza a cada cinco minutos, com nova tentativa após 30 segundos em caso de falha e validade de 15 minutos. As renovações podem antecipar a consulta. As falhas mantêm a leitura anterior no detalhe. Uma janela já renovada deixa de orientar a rota.

O painel, a classificação e a seleção automática usam a mesma função de roteamento. A margem considera a janela mais restritiva aplicável ao modelo, a reserva mínima de cinco pontos percentuais e até 35 pontos adicionais proporcionais ao tempo restante. A atividade de cada nível também influencia a decisão. O painel separa essa cota dos tokens informados pelas chamadas locais em 24 horas. A contagem de chamadas verificadas exige correspondência entre a tentativa, a última verificação bem-sucedida e a conclusão da execução.

## Interface

Todas as conversas usam a mesma fila. Cada projeto executa uma tarefa por vez e projetos diferentes rodam em paralelo até o limite configurado. Trocar de projeto mantém as tarefas em execução. Fechar o aplicativo interrompe os agentes e guarda as tarefas que ainda não começaram. Um plano interrompido oferece Retomar. Um perfil só pode ser aberto por um processo.

Os textos em português são a origem das traduções. Ao criar um texto na interface, use `t("…")` e inclua a linha em `native/src/i18n.tsv`, com português, inglês e espanhol separados por tabulação. Um teste acusa os textos sem tradução. As mensagens do motor e as descrições dos modelos de orquestração ficam em português.

Para capturar uma aba das configurações no modo --smoke, defina `NEURAL_SMOKE_SETTINGS` com o nome em português, como `Execução`.

## Linha de comando

`neural-cli "tarefa" --cwd PASTA` envia uma tarefa pelo terminal. Use `neural-cli --help` para as demais opções. A linha de comando usa o mesmo perfil do aplicativo.

## Importar a V2

Em Configurações, Dados, escolha um perfil encontrado ou outra pasta com `neural.db`. O perfil de origem é apenas lido. Repetir a importação não duplica conversas.

## Pacote

Execute `native/package.ps1` para gerar `dist/Neural-native-VERSÃO-x64.zip`. Extraia os três executáveis na mesma pasta e abra `neural.exe`. O aplicativo dispensa Python e Node. O Git é necessário para revisão, desfazer e partes paralelas.
