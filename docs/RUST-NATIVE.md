# Neural desktop em Rust

A referência de comportamento é a V2 do commit 939b71d. A interface é a mesma página da V2, `view.html`, incorporada ao executável. Uma janela em Rust exibe essa página com o WebView2 do Windows, e um servidor em Rust em 127.0.0.1 atende às mesmas rotas do core em Python. O aplicativo também incorpora a configuração padrão e o SQLite. Agy, Codex e Claude permanecem integrações externas com as assinaturas locais.

O código fica em `native/src`: `server.rs` tem as rotas, `main.rs` e `window.rs` têm a janela, e `bridge.js` substitui o preload do Electron e desenha os botões da janela. Uma mudança em `view.html` vale para a V2 e para o app em Rust.

## Como validar

Na pasta native, execute `cargo test --locked` para testes isolados. Com o Python de desenvolvimento instalado, `cargo test --locked -- --include-ignored` compara as decisões com a V2 e troca eventos em um banco temporário criado pelo core original. O executável dispensa o Python.

Para capturar uma tela, defina `NEURAL_SMOKE_SCREENSHOT` com o caminho de um PNG e execute `neural.exe`. `NEURAL_SMOKE_JS` roda um trecho na página antes da captura, `NEURAL_SMOKE_MS` define a espera e `NEURAL_HOME` escolhe um perfil de teste. O Electron aceita as mesmas variáveis de script e espera em `npm run smoke`, o que permite comparar as duas telas.

## Critérios de paridade

| Área | O que está pronto e testado | Limites conhecidos |
|---|---|---|
| Desktop | Mesma página da V2. Boas-vindas, conversa, dez abas de configurações, Terminal e MCP, saldos, tema claro e espanhol foram comparados com o Electron em 1440 por 900 | O login interativo, o leitor de tela e o arraste da janela com o mouse não foram validados. Os botões da janela são desenhados pela página, então o menu de encaixe do Windows 11 não aparece ao passar o mouse |
| Roteamento | Comparação de 31.104 cenários com a V2, consulta real dos três saldos, pausas persistentes e retirada manual da pausa | |
| Orquestração | Modelos de uma ou várias etapas, divisão em partes paralelas com cópias isoladas, integração, agente para conflitos, verificação com base anterior e retomada, com CLIs simuladas. Com Claude e Agy reais, pela interface: classificação automática, três projetos ao mesmo tempo, plano em duas partes paralelas, parar, retomar, continuar, revisar e desfazer | O Codex estava sem cota no teste real. Só a troca para outra IA foi conferida. Os modelos dupla, ataque-defesa e conselho só rodaram com CLIs simuladas |
| Armazenamento | Eventos SQLite v1, fila que sobrevive ao reinício, anexos, backup, restauração e importação da V2 a partir de cópia | |
| Terminal e MCP | Ações do projeto, descoberta, seleção por projeto, aprovação e teste de servidores | |
| Brain | Mesma cena em three.js da V2 | O desempenho não foi medido |
| Linha de comando | `neural-cli` com as opções da V2 | |
| Distribuição | Pacote portátil Windows x64, aberto a partir de uma pasta limpa | Não há instalador nem assinatura digital. Exige o WebView2, que vem com o Windows 11 e com o Edge no Windows 10 |

O app em Rust é a versão principal do Neural. Ele usa perfil próprio e importa somente cópias. A V2 continua no repositório para comparação e retorno.


## Conversas da prévia Rust

A aplicação usa o perfil Neural Rust Preview em APPDATA. Os eventos da V2 são testados em uma pasta temporária e o histórico original permanece separado. O painel de revisão usa árvores de um Git auxiliar, fora da pasta do projeto. Se o Git estiver indisponível, a tarefa continua e o aplicativo informa a indisponibilidade da revisão.

O servidor aceita somente pastas escolhidas no seletor nativo. Cada abertura gera um token, exigido para enviar tarefas e ler execuções e saldos. O endereço usa a porta 47615 para a página manter tema e idioma. Se ela estiver ocupada, o app usa outra porta e essas duas preferências voltam ao padrão naquela sessão.

## Revisão e desfazer

Cada tarefa usa um bloqueio por pasta no perfil. A interface registra a decisão de manter e pede confirmação antes de desfazer o conjunto. Arquivos ignorados pelo Git ficam fora das capturas. Alterações manuais durante a execução também podem aparecer na revisão. Depois da captura final, divergências de conteúdo impedem a restauração daquele arquivo. Links e junções não são seguidos na restauração.

Os testes cobrem o índice real do projeto, arquivos novos, removidos e binários, edições posteriores, repetições e conflitos de revisão. Uma CLI simulada escreve um arquivo em um projeto temporário e o teste confirma a restauração do conteúdo anterior.

## Planos e roteamento

Na pasta native, execute `cargo build --locked --bins` para gerar `neural.exe` e `neural-probe.exe`. Mantenha os dois na mesma pasta. O auxiliar Rust precisa do subsistema de console do Windows para consultar Claude em uma sessão privada. O aplicativo gráfico cria esse processo sem janela, limita a consulta a 18 segundos e não altera o arquivo de configurações do usuário. O auxiliar usa uma StatusLine temporária e só envia Enter após reconhecer a descrição do comando local `/usage`. A consulta abre em uma pasta em que você já confiou no Claude Code. Sem nenhuma, o Claude pede confiança e o saldo fica indisponível. Uma solicitação de login ou confiança exige intervenção fora da consulta.

Use `target/debug/neural.exe --check-balances` para contar janelas das três CLIs sem imprimir o saldo nem enviar tarefas. No teste local, Agy retornou quatro janelas, Claude e Codex retornaram duas cada.

Agy usa `usage --json`. Codex consulta `account/rateLimits/read` via app-server. O app os consulta no máximo a cada 45 segundos, enquanto a página pede, e eles deixam de orientar a distribuição após 150 segundos. Claude lê a cada pedido o arquivo compatível com a V2 em `~/.neural/claude-limits.json`. O console atualiza a cada cinco minutos, com nova tentativa após 30 segundos em caso de falha e validade de 15 minutos. As renovações podem antecipar a consulta. As falhas mantêm a leitura anterior no detalhe. Uma janela já renovada deixa de orientar a rota.

O painel, a classificação e a seleção automática usam a mesma função de roteamento. A margem considera a janela mais restritiva aplicável ao modelo, a reserva mínima de cinco pontos percentuais e até 35 pontos adicionais proporcionais ao tempo restante. A atividade de cada nível também influencia a decisão.

## Interface

Todas as conversas usam a mesma fila. Cada projeto executa uma tarefa por vez e projetos diferentes rodam em paralelo até o limite configurado. Trocar de projeto mantém as tarefas em execução. Fechar o aplicativo interrompe os agentes e guarda as tarefas que ainda não começaram. Um plano interrompido oferece Retomar. Um perfil só pode ser aberto por um processo.

Os textos ficam em `view.html`, em português, inglês e espanhol. As mensagens do motor ficam em português.

## Linha de comando

`neural-cli "tarefa" --cwd PASTA` envia uma tarefa pelo terminal. Use `neural-cli --help` para as demais opções. A linha de comando usa o mesmo perfil do aplicativo.

## Importar a V2

Execute `neural-cli --import PASTA` com um perfil que contenha `neural.db`. O perfil de origem é apenas lido. Repetir a importação não duplica conversas.

## Pacote

Execute `native/package.ps1` para gerar `dist/Neural-native-VERSÃO-x64.zip`. Extraia os três executáveis na mesma pasta e abra `neural.exe`. O aplicativo dispensa Python e Node. O Git é necessário para revisão, desfazer e partes paralelas.
