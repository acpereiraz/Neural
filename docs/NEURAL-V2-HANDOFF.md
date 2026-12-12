# Neural V2 — Pendências para o Claude

Base conferida em 12/12/2026 · branch `main` · código até `e982540`

## Por onde começar

O Neural é um aplicativo Windows instalável. O Electron apresenta o trabalho, o Python coordena Agy, Codex e Claude pelas contas do usuário e o SQLite guarda o histórico local. Preservar esse modelo, o visual aprovado e os formatos de eventos existentes. Hospedagem comercial fica fora desta etapa.

**Primeira entrega sugerida** — fechar a recuperação de estratégias com um teste de interrupção antes de ampliar a autonomia. Em paralelo ao planejamento do benchmark, separar a validação local das rodadas que consomem cota. Os itens abaixo são pendências e propostas de aceite.

Se o checkout não incluir `e982540`, conferir a versão antes de implementar. Os 11 commits entre `9b91809` e `e982540` estavam locais na preparação deste documento. Os TDDs também tinham edições locais. Este resumo pode ser lido separadamente.

## Evidências e limites da base

| Evidência da rodada anterior | O que ainda precisa ser demonstrado |
|---|---|
| 130 testes Python passaram com CLIs simulados | Execução de tarefas reais nos três provedores |
| Electron exibiu a última tarefa após 10 mil eventos sintéticos em 480 ms na última execução | Uso prolongado, histórico real, consumo de memória e interação durante streaming |
| 30 aberturas em processos novos, com perfis novos e CLIs simulados como ausentes. Mediana de 741 ms e p95 de 795 ms | Instalação limpa, atualização com histórico, foco e interação real. O teste mediu o carregamento da tela e a presença dos controles. Login ficou fora |
| Agy 1.5.30, Codex 0.176.0 e Claude 2.1.154 anunciaram os argumentos configurados na ajuda local | Garantias efetivas de leitura, escrita e bloqueio em cada versão |
| Queda real entre checkout e recibo coberta por teste, restauração em diretório novo testada | Queda durante escrita parcial, atualização interrompida e retomada de estratégias com várias etapas |

Já existem fila persistente, rodízio por projeto, recibos por parte, revisão por versão, anexos isolados, comparação JUnit, limite de contexto, painel de métricas, diffs paginados, Cérebro por tentativa e alternativa sem WebGL. Reutilizar esses componentes.

## 1. Recuperação, permissões e revisão — M1 e M2

- [x] **Retomar estratégias.** Feito: `planned` grava `steps`, `level`, `task` e `deps`; cada etapa grava `part_ready` (resposta, nível herdado, verificado, árvore) ou `step_skipped` com `part`; `run_resumed()` retoma pelo plano gravado. Testes `test_strategy_resume_*` em `test_e2e.py` (queda antes do revisor, duas retomadas simultâneas, etapa paralela e etapa pulada). Limites: etapa paralela interrompida roda de novo inteira; estratégias gravadas antes desta mudança não retomam. Pedido original: Em `neural.py`, `resumable()` exclui execuções com `strategy`. Usar `solve_strategy()`, `reserve_resume()` e `run_plan()` como pontos de entrada. Persistir o plano efetivo, a identidade de cada etapa, suas dependências e a revisão confirmada. Interromper uma estratégia após o executor e antes do revisor. Duas retomadas simultâneas devem produzir uma continuação e chamar apenas o revisor. Incluir etapas paralelas e etapas puladas por verificação.
- [x] **Reconciliar escritas parciais.** Feito: `reserve_resume()` classifica cada arquivo como aplicado, não aplicado ou editado depois. Se houver dúvida, recusa sem reaplicar nem reservar continuação. A re-enfileiração saiu de `serve()` para `requeue()`. Testes: `test_exit_between_two_files_keeps_manual_edit_and_blocks_dependents` (processo derrubado entre dois arquivos) e `test_exit_after_admission_dispatches_once_and_retry_reuses_the_run`. Limites: a inspeção é a mensagem com a lista de arquivos, sem tela própria; um estado meio aplicado e sem edições também é recusado, e o usuário decide. Pedido original: Interromper `merge_part()` entre dois arquivos, editar um deles manualmente e reiniciar. Preservar a edição, identificar os arquivos incertos e oferecer inspeção. Não reaplicar a parte nem liberar dependentes enquanto houver ambiguidade. Cobrir também queda após admissão e antes do primeiro despacho, com reenvio da mesma chave.
- [ ] **Validar as permissões na prática.** Em perfil descartável, testar os três adaptadores em planejamento. Comparar o estado dos arquivos antes e depois. Uma versão incompatível deve bloquear o despacho com motivo visível. Em `app/main.js`, testar IPC de outro frame, pasta removida, junção do Windows e troca de destino após o vínculo. Garantir recusa antes de qualquer escrita.
- [ ] **Ligar evidência à revisão.** Depois de um merge que altere o conteúdo, mostrar os testes anteriores como históricos até verificar a árvore integrada. Repetir com falha preexistente, nova falha, caso removido, resultado instável e relatório incompleto. A revisão de A deve continuar válida apenas para A quando surgir B. Testar reconexão durante upload e envio, inclusive seleção e rolagem.
- [ ] **Completar o contexto da tentativa.** Estender o manifesto com critério de conclusão, revisões de origem, arquivos autorizados e referências das provas. Testar a passagem entre provedores com sessão vazia. O próximo agente deve receber pendências e mudanças relevantes sem depender do histórico privado do anterior.

## 2. Interface, acessibilidade e distribuição — M3

- [~] **Parcial (navegador embutido, sem Narrador real).** Corrigidos: histórico como `button` com status em texto (antes `role="listitem"` e status só por cor); `aria-expanded` no menu; foco vai para o título ao abrir conversa (antes caía no `body`); estado da conversa como `role="status"`; nomes da paleta, do menu ⋯ e do fechar continuação; painel das Configurações como `tabpanel`; agentes do Cérebro acessíveis pelo teclado também com WebGL (`#agentKeys`), canvas oculto do leitor. Conferidos sem mudança: boas-vindas modal com foco inicial, Esc devolve o foco, setas nas abas. Travado em `tests/desktop.js`. Falta: Narrador de verdade e o fluxo de seleção de pasta no app empacotado. Pedido original: Em `view.html`, percorrer boas-vindas, seleção de pasta, chat, atividade, revisão, plano e Cérebro usando apenas teclado e Narrador. Conferir foco ao abrir e fechar diálogos, nomes completos, estados anunciados e acesso aos mesmos dados sem WebGL.
- [~] **Parcial.** Os 9 tamanhos (100%, 150% e 200% emulados pelo viewport CSS) estão sem rolagem horizontal e com a caixa de mensagem visível. Corrigido: com 200% em 960 × 600 a conversa ficava com 0 px de altura; agora há um layout compacto abaixo de 520 px de altura. Contraste AA sem falhas nos temas claro e escuro (varredura automática na conversa). Adicionado `forced-colors` (alto contraste): pontos de status mantêm a cor e o item selecionado ganha contorno. Movimento reduzido já existia. Falta: conferir o alto contraste no Windows real, nomes longos, binários, patch de 6 mil linhas e dois ramos (precisam de histórico com alterações) e guardar capturas. Pedido original: Testar 960 × 600, 1024 × 768 e 1440 × 900 com zoom de 100%, 150% e 200%. Cobrir temas claro e escuro, alto contraste e movimento reduzido. Validar nomes longos, binários, patch de 6 mil linhas e dois ramos com o mesmo agente. Guardar capturas e registrar qualquer controle inacessível.
- [ ] Simular um provedor lento, outro ausente e outro conectado. Exibir o resultado de cada um assim que chegar. Testar retorno do login, motivo da espera e ação direta para cota, conflito ou revisão.
- [ ] Gerar o instalador com `npm run dist` e validar em VM Windows limpa e em atualização com histórico. Conferir dependências de Python, Git e CLIs, migração interrompida, restauração, contagens, hashes e ausência de despachos durante a leitura do histórico. Medir 30 aberturas até a primeira interação, com meta de p95 abaixo de 2 s. Medir autenticação separadamente.

## 3. Benchmark real e roteamento adaptativo — M4

**Começar com uma execução simulada do protocolo.** Antes de consumir cota, apresentar ao usuário os provedores, o volume, o teto de tempo e tokens e as regras de parada. Usar projetos descartáveis sem segredos. As medições anteriores não determinam qual agente vence.

1. Preparar quatro classes de tarefa com dez casos reservados por classe. Sugestão inicial de classes — correção de bug, implementação, refatoração e testes. Definir critérios verificáveis e a mesma revisão inicial para cada caso.
2. Comparar agente único, escalada e revisão independente. Fazer três repetições por estratégia em horários alternados. São **360 execuções de cenário**, possivelmente com várias chamadas cada. Em `config.json`, `economia` ainda permite escalada e `dupla` pode dispensar o revisor. Controlar essas condições no experimento.
3. Registrar caso, classe, estratégia, versão do CLI, agentes, tentativas, revisão, resultado da verificação, decisão humana, duração e tokens conhecidos. Incluir tentativas descartadas. Separar falhas de infraestrutura das falhas de solução e apresentar também o resultado global.
4. Publicar por classe a taxa de solução verificada, aceitação entre decisões humanas, regressões, p50/p95 de duração, dispersão e cobertura da telemetria. Dividir todos os tokens conhecidos pelas soluções verificadas. Com zero soluções, informar gasto e zero sucessos. Uso ausente permanece desconhecido.
5. Em `classify()`, `estimate()` e `solve_strategy()`, preservar nível e estratégia manuais. No automático, propor a opção de menor custo entre as que atingirem a qualidade acordada para a classe. Mostrar justificativa e custo estimado. Sem evidência suficiente, manter o comportamento atual. Validar em casos reservados antes de ativar a mudança.

## 4. Funcionalidades condicionadas aos resultados

| Entrega | Quando avançar | Aceite mínimo |
|---|---|---|
| Editor visual de estratégias | Duas estratégias internas já retomam pelo mesmo contrato | Editar etapas, dependências, papéis e limites. Recusar ciclos, simular antes de salvar e restaurar a versão anterior |
| Arena | Isolamento e medição de custo comparáveis no benchmark | Comparar alternativas sobre a mesma base, com diffs, testes, tempo e tokens lado a lado. Aplicar somente a alternativa escolhida |
| Memória contextual por projeto | O manifesto demonstrar repetição relevante | Registrar origem, revisão, validade e revogação. Permitir consultar, corrigir e apagar. Provar isolamento entre projetos e invalidação após mudança da fonte |

O cache atual de classificação usa o texto normalizado da tarefa em `task_key()`. Ele não comprova memória contextual por projeto. Testar o mesmo pedido em duas pastas com regras diferentes.

## Validação e entrega

Rodar na raiz do repositório com as dependências instaladas.

```powershell
git status -sb
git log -5 --oneline
python -m unittest discover -s tests -q
npm run test:desktop
git diff --check
```

Testes de referência em [test_e2e.py](../tests/test_e2e.py), [test_edge.py](../tests/test_edge.py) e [desktop.js](../tests/desktop.js). Consultar o [TDD técnico](TDD.md), seções 6 a 8 e casos T01–T12, e o [TDD visual](TDD-V2.md) no checkout atualizado.

Registrar por entrega o cenário reproduzido, o teste adicionado, os resultados e os limites restantes. Manter commits pequenos em inglês, no padrão da `main`, com **Antonio C. Pereira como único autor e committer**, sem `Co-authored-by`. Preservar edições locais alheias. Manter os commits locais até autorização para publicar.
