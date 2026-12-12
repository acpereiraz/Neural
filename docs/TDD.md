# Neural — Design técnico da evolução desktop

**Revisão 0.4 · 12/12/2026 · Proposta de engenharia**

Base analisada: revisão Git `70e6f18`, Windows. A aprovação visual das Figuras 1 e 2 permanece registrada no [TDD da interface V2](TDD-V2.md). O [documento 0.3](TDD-0.3.md) conserva o catálogo anterior de funcionalidades e seus identificadores. Em caso de divergência sobre prioridades ou comportamento futuro, prevalece esta revisão.

## 1. Objetivo e critério de entrega

O Neural é um aplicativo instalável para Windows. A pessoa escolhe uma pasta e usa as próprias contas de Agy, Codex e Claude. O Electron apresenta o trabalho, um processo Python coordena as chamadas e o SQLite guarda o histórico local. Cada CLI envia ao respectivo provedor o contexto que recebe ou acessa. A evolução proposta funciona sem conta Neural e sem infraestrutura hospedada.

**Meta da próxima versão.** Conseguir responder, mesmo depois de reiniciar o aplicativo, a quatro perguntas sobre qualquer alteração: quem a produziu, qual versão foi testada, o que entrou na pasta e o que ainda depende do usuário.

**Cenário de aceite.** A pessoa pede a correção de uma busca vazia e anexa um print. Neon escala, Astra implementa, Sonnet revisa. A pessoa abre outra conversa enquanto o arquivo é enviado, volta, examina o diff e pede ajuste. O core reinicia durante a integração. Na volta, a primeira revisão continua disponível, a segunda tem estado próprio, o print pertence à conversa original e o inspetor explica quais testes valem para o conteúdo atual. Uma edição manual posterior sobrevive à operação de desfazer ou aparece como conflito antes de qualquer substituição.

## 2. Diagnóstico da versão atual

Já existem histórico SQLite em WAL, eventos SSE, classificação local e cache, nove níveis, estratégias, continuidade de sessão, dependências, cópias isoladas em planos, integração de três vias, Git sombra e verificação antes/depois. A interface já oferece conexões, paleta, ajustes de largura, atalhos, temas, conversa, diff, testes e Cérebro. Reutilizar esses caminhos. A revisão 0.3 ainda descrevia parte deles como trabalho futuro.

As linhas abaixo referem-se à revisão analisada. **Reproduzido** indica um experimento executado. **Inspeção** indica uma condição observada no código e seu risco, ainda sem reprodução de ponta a ponta. P0 bloqueia ampliar a autonomia de escrita. P1 fecha o fluxo diário da V2. P2 depende das medições da seção 8.

| Prioridade e evidência | O que pode acontecer | Onde verificar | Decisão |
|---|---|---|---|
| P0 · Reproduzido | Só “API web” termina e “API” também aparece pronta. O prefixo do texto funciona como identidade. | [resumable](../neural.py#L877) | Guardar ID estável por parte e recibo de integração. T01–02. |
| P0 · Inspeção | O registro de duplicidade pode sobreviver à queda anterior à criação da execução. Uma repetição recebe sucesso sem ID que permita reencontrá-la. | [POST /task](../neural.py#L1384) | Persistir pedido, execução e fila na mesma transação. T03. |
| P0 · Inspeção | O término do CLI pode ser registrado antes do diff e do merge. Uma retomada pode reutilizar trabalho que ficou só na cópia temporária. | [solve](../neural.py#L630) e [run_plan](../neural.py#L977) | Distinguir execução, integração e verificação. T02 e T04. |
| P0 · Inspeção | Cada plano tem seu próprio lock de escrita. Duas execuções independentes na mesma pasta podem atribuir as mesmas edições a autores diferentes. | [snapshots](../neural.py#L646) e [integração](../neural.py#L949) | Coordenar por pasta compartilhada e validar o estado antes de escrever. T04. |
| P0 · Inspeção | Uma falha anterior deixa passar outra regressão. O verificador compara o sucesso global e conserva só os últimos 500 caracteres. | [verify_ok](../neural.py#L669) e [decisão de escalada](../neural.py#L718) | Comparar os casos e executar novamente sobre a integração. T05. |
| P0 · Inspeção | “Manter alteração” registra o ID da conversa no armazenamento do navegador. Outro patch pode herdar a decisão e outra porta pode perder o registro. | [estado da revisão](../view.html#L1151) e [ação](../view.html#L1512) | Decisão por alteração no SQLite. T06. |
| P0 · Inspeção | A troca de conversa salva texto, força rolagem ao fim e usa anexos globais. Um upload atrasado pode chegar ao rascunho errado. | [seleção](../view.html#L1235) e [anexos](../view.html#L1895) | Vincular upload e rascunho ao contexto de origem. T07. |
| P1 · Inspeção | A rota achata partes paralelas e o inspetor usa o primeiro arquivo e a verificação mais recente da execução. Isso sugere autoria e sequência que podem nunca ter existido. | [rota](../view.html#L1092) e [inspetor](../view.html#L1525) | Desenhar dependências reais e separar evidências por escopo. T08. |
| P1 · Inspeção | O diff para depois de 5 mil linhas e pode esconder justamente a alteração importante. A criação do WebGL ocorre antes da experiência inicial. | [diff](../view.html#L1429) e [renderer](../view.html#L924) | Paginar por arquivo e inicializar o 3D ao abrir Cérebro. T09–10. |

### Prova mínima da retomada

Em um teste com `read_events` substituído em memória, fornecer `plan_start(p)`, `planned(p, ["API", "API web"])`, `task(t, parent=p, "API web")`, `run_end(t, ok, "web")` e `plan_end(p, interrupted)`. A função retornou `{0: "web", 1: "web"}`. Somente o índice 1 corresponde ao texto executado. Para trabalho com escrita, ainda é necessário confirmar o resultado na pasta antes de reutilizá-lo.

## 3. Arquitetura de destino

O *harness* é a lógica que prepara o contexto, restringe ações, executa o CLI, observa efeitos e decide o próximo passo. Ele vive no sidecar. Começar extraindo funções pelas fronteiras abaixo, mantendo as entradas atuais da linha de comando e do Electron.

```mermaid
flowchart LR
    UI[Conversa · Revisão · Cérebro] -->|comando| API[HTTP local]
    API --> K[Coordenador Python]
    K -->|transação curta| DB[(SQLite)]
    DB -->|eventos confirmados| SSE[SSE]
    SSE --> UI
    K --> Q[Fila por pasta e provedor]
    Q --> A[Adaptadores Agy · Codex · Claude]
    A -->|observações| K
    K --> W[Cópias · Git sombra · integração]
    W --> V[Verificação da revisão]
    V --> K
```

| Componente | Responsabilidade e limite |
|---|---|
| Electron main e preload | Seletor nativo, vínculo de pasta, login oficial, controles da janela. Validar origem, frame e argumentos de cada IPC. Aceitar somente ações e provedores registrados. |
| Renderer | Uma projeção compartilhada alimenta conversa, Atividade, revisão e malha. Guardar localmente foco, rolagem e seleção. Renderizar mensagens do core por código em pt/en/es. |
| Coordenador | Validar transições com funções determinísticas. Persistir a decisão e seu evento juntos. Receber relógio, identificadores e resultados externos como dados nos testes. |
| Adaptador por CLI | Informar versão e capacidades, construir argumentos, normalizar ações, sessão, cota e uso. Guardar valores desconhecidos como ausentes. Gravar amostras de contrato por versão com dados pessoais removidos. |
| Área de trabalho | Controlar acesso concorrente, snapshots, alterações, conflitos, aplicação e desfazer. A unidade de escrita é a pasta física, inclusive quando aparece em dois projetos. |
| Verificador | Ligar resultado, comando e ambiente ao conteúdo testado. Um agente pode propor conclusão. A regra de aceite avalia evidência e requisitos pendentes. |

### Identidade e persistência propostas

Adicionar tabelas gradualmente ao arquivo atual. Usar IDs completos para novas entidades e manter os IDs antigos como referências imutáveis. Só abreviar na apresentação.

| Registro | Campos mínimos e invariantes |
|---|---|
| projects / conversations | ID, raízes autorizadas, projeto da conversa e configurações versionadas. Canonicalizar caminhos do Windows e resolver aliases antes de comparar raízes. |
| submissions / runs | Chave única por projeto, hash canônico do pedido, ID da execução, modo, política, versão da estratégia, estado e revisão monotônica. Uma submissão em lote recebe um ID pai. |
| parts / dependencies | ID estável dentro do plano, objetivo, critério, pais e resultado integrado. Aresta única por par. Rejeitar ciclos, dependências ausentes e IDs repetidos antes de iniciar qualquer CLI. |
| attempts | Parte, número único, diretório, provedor, versão, papel, sessão, horários, manifesto e resultado. Só a tentativa corrente pode liberar dependentes. |
| changesets / checks | Base, árvore candidata, árvore integrada, arquivos, digest do patch e relatório vinculado à árvore verificada. Guardar referências recuperáveis aos objetos do Git sombra. |
| decisions / operations | Ação, autor local, escopo, revisão esperada, digest, chave da operação, estado e recibo. Uma decisão anterior continua no histórico quando a proposta muda. |
| events | Preservar sequência e payload v1. Novos eventos incluem versão, projeto, conversa, execução, parte, tentativa e revisão quando aplicáveis. Índices por execução e por sequência do projeto. |

### Ciclo de vida e recuperação

1. **Admissão.** Resolver o projeto, validar anexos e permissões, calcular hash e inserir recibo, execução em fila e primeiro evento numa transação. Mesma chave e conteúdo recuperam o ID. Conteúdo diferente devolve conflito. A resposta HTTP só sai após o commit.
2. **Despacho.** Selecionar trabalho elegível em rodízio por projeto com limites globais e por CLI. Persistir a tentativa e a área de trabalho antes de iniciar o processo. Espera por cota, dependência ou usuário libera a vaga. Verificar cancelamento novamente antes de despachar.
3. **Execução.** Gravar observações e uso por tentativa. Diferenciar erro de infraestrutura, cota, falta de autenticação, requisito ausente e erro de solução. Limitar tentativas, duração e replans por política congelada na entrada. Pergunta ao usuário suspende a parte com motivo e ação.
4. **Integração.** Para escrita isolada, capturar a árvore candidata, registrar intenção de merge e verificar o estado atual sob exclusão por pasta. Usar integração de três vias em área temporária. Conferir a base novamente antes de publicar. Preservar conflito e edição manual. Sem isolamento, serializar toda a janela entre snapshot inicial e final, inclusive entre planos distintos.
5. **Confirmação.** Verificar a árvore integrada. Registrar recibo, estado da parte e liberação de dependentes na mesma transação. Mudança vazia exige evidência de conclusão ou motivo explícito. Só limpar a cópia depois de confirmar a gravação e a recuperação do resultado.
6. **Queda e cancelamento.** SQLite e disco têm fronteiras diferentes. Na abertura, comparar intenção, processo, base e resultado. Se o efeito já estiver comprovado, finalizar o recibo. Se a situação for ambígua, preservar a cópia e oferecer inspeção. Cancelar impede novos despachos e mantém os efeitos já observados disponíveis para conferência.

### Contrato da API local

| Operação | Resultado exigido |
|---|---|
| POST /task | Preservar `ok` e `mode`. Devolver também `run_id`, estado, revisão e indicação de duplicata. Clientes antigos sem chave recebem um novo ID por pedido. |
| POST /resume | Reservar a continuação atomicamente por execução original. Repetição devolve a mesma continuação. Histórico ambíguo exige conferência das partes. |
| GET /runs/{id} e GET /events | Snapshot inclui último cursor consistente. Reconectar a partir dele e ignorar duplicatas. Como a sequência é global, lacunas de outro projeto são normais. Cursor expirado exige novo snapshot. |
| POST /diff | Aceitar execução e revisão, com paginação por arquivo. Informar total, próximo cursor, binários e cortes. Preservar resposta legada para clientes atuais. |
| POST /decisions | Validar projeto, tentativa, escopo, digest e revisão esperada. Repetição idêntica é idempotente. Em conflito devolver 409 e referência à revisão vigente. |
| POST /cancel e /undo | Cancelar informa se há trabalho em reconciliação. Desfazer compara o estado corrente por arquivo e devolve itens restaurados, preservados e conflitantes. |

## 4. Regras do harness

**Contexto.** Construir um manifesto por tentativa com objetivo, critérios, decisões, arquivos autorizados, revisões dos pais, referências de testes, ferramentas disponíveis e orçamento. Na passagem entre agentes, enviar primeiro as pendências e o delta relevante. Buscar trechos adicionais sob demanda. Guardar apenas referências a dados sensíveis. Se um requisito indispensável exceder o limite, propor divisão explícita. Testar a passagem com sessão vazia no provedor seguinte.

**Qualidade.** Capturar relatório estruturado quando houver, por exemplo JUnit XML. Comparar IDs de casos e cobertura prevista antes/depois, distinguindo nova falha, falha preexistente, caso ausente e teste instável. Para um comando opaco, mostrar código de saída e “comparação inconclusiva” quando as duas rodadas falharem. Guardar o relatório redigido com retenção configurável e mostrar trecho navegável. Um requisito sem prova permanece pendente mesmo se a suíte passar.

**Roteamento.** Preservar a escolha explícita da pessoa. No automático, iniciar com a estratégia mais barata que passou na avaliação daquela classe. Classificar separadamente indisponibilidade, limitação de cota e capacidade técnica. Só transferir quando o próximo adaptador puder cumprir as mesmas restrições. Exibir motivo e custo estimado. Valores de assinatura e uso ausente continuam identificados como estimativas ou desconhecidos.

**Permissões.** Hoje o modo é traduzido por configuração em argumentos por CLI. Fixar a configuração efetiva por tentativa, validar a capacidade por versão e impedir início quando faltar uma garantia exigida. Vincular as pastas pelo seletor nativo, conferir novamente na API e restringir anexos ao projeto e à conversa. Validar remetente e frame principal antes de operações IPC, inclusive ao abrir caminhos. Testar caminhos por junção do Windows e troca de raiz. Explicitar que desfazer arquivos cobre apenas efeitos locais observáveis. Operações remotas requerem recibo próprio.

## 5. Interface V2 e comportamento

A [tela de revisão](assets/neural-v2-revisao.png) e a [malha aprovada](assets/neural-v2-cerebro-malha.png) continuam sendo as referências visuais. O fluxo abaixo especifica os estados necessários para tornar essas referências utilizáveis com dados reais.

| Tela | Mudança proposta | Critério observável |
|---|---|---|
| Boas-vindas | Cabeçalho integrado ao fundo, conexões e pasta sem caixas, ação primária lilás. Verificação independente por CLI com estados verificando, conectado, login necessário, ausente e sem resposta. | Um CLI lento não retarda o estado dos demais. Ao voltar do login, revalidar o provedor. Conservar a pasta se o seletor for cancelado. |
| Conversa | Identificar rascunho por projeto e conversa, inclusive nova conversa. Guardar texto, anexos, posição de leitura, seleção e envio pendente. O upload carrega a chave de origem desde o início. | Mudar de conversa durante upload, envio ou resposta preserva o conteúdo de ambas. Mostrar “novas mensagens” sem deslocar quem está lendo. |
| Atividade | Agrupar por “Precisa de você”, “Em andamento” e “Recentes”, com filtro explícito de projeto. Cada linha mostra o motivo da espera e uma ação direta. | Uma aprovação abre o diff correspondente. Um conflito apresenta os arquivos. Uma espera por cota mostra a próxima tentativa conhecida. |
| Revisão | Mostrar “Já alterado na pasta” quando o core escreve diretamente. “Marcar como revisado” registra leitura. Reservar “Aplicar” para uma proposta retida em cópia isolada. Permitir ver alterações desde a última decisão. | O usuário identifica antes do clique se a ação escreve em disco. Um ajuste novo volta a aguardar revisão. Um diff incompleto indica quantas linhas faltam. |
| Testes e plano | Mostrar revisão testada, quantidade por categoria, comando e motivo de omissão. Exibir dependências, integração e bloqueio por parte. | Se o merge mudou o conteúdo, os testes anteriores aparecem como históricos até a nova verificação. |
| Cérebro | Em Execução atual, enfatizar a rota ativa. Exibir o nome dos ociosos ao focar ou apontar. Em Rede completa, reposicionar rótulos nas bordas. Aresta significa transferência registrada. Ramos independentes convergem em um nó de integração. | Selecionar uma tentativa mostra arquivos e testes próprios. Evidência coletiva recebe o título “Resultado da execução”. Repetições do mesmo agente aparecem em ordem selecionável. |
| Configurações | Mostrar origem e escopo da permissão, pasta efetiva, versão dos três CLIs e ação para corrigir pendências. | Alterar o padrão durante uma tarefa mostra em quais chamadas futuras a mudança terá efeito. |

### Dimensões, acessibilidade e desempenho

Manter grafite, ação lilás, tipografia local e fundo discreto. No desktop amplo, deixar a revisão redimensionável e preservar a largura preferida. Abaixo de 1200 px, recolher a navegação. Abaixo de 1100 px, usar revisão integral e devolver foco ao arquivo de origem ao fechar. Nomes longos têm alternativa acessível com caminho completo. Testar em 960 × 600, 1024 × 768 e 1440 × 900, com zoom de 100%, 150% e 200%, temas claro e escuro, alto contraste e movimento reduzido.

O chat e a revisão devem abrir com WebGL indisponível. Criar a cena sob demanda, suspender o ciclo de renderização quando oculta e oferecer a mesma sequência em lista navegável. Anunciar conclusão, bloqueio e erro em região de status. Evitar leitura de cada token. Testar o ciclo completo com teclado e Narrador, incluindo foco após reabrir o inspetor.

## 6. Migração e publicação

1. Criar backup consistente pela API do SQLite com o aplicativo em modo de manutenção. Incluir referências Git e configurações necessárias. Validar restauração em diretório temporário antes de migrar.
2. Aplicar migrações aditivas com versão e transação. Importar projetos do arquivo local e preferências acessíveis da origem atual. Manter eventos v1 legíveis. Não deduzir aprovação por patch de um marcador antigo de conversa. Identificar histórico sem prova como “revisão anterior sem versão”.
3. Reprocessar eventos antigos com leitura pura. Comparar contagem de execuções, pendências e artefatos antes de ativar as novas projeções. Submissões antigas sem ID exigem reconciliação se a correspondência for incerta.
4. Liberar leitura primeiro, depois escrita isolada por projeto. Testar atualização do instalador em VM limpa e com histórico. Confirmar dependências do Python, Git e CLIs no assistente. Medir instalação até a primeira tarefa.
5. Em regressão, interromper novas admissões, drenar ou preservar tentativas, desativar a funcionalidade e exportar as decisões novas antes de restaurar. Nunca sobrescrever a pasta de trabalho ao restaurar só o banco. Conferir os efeitos externos antes de retomar.

## 7. Desenvolvimento guiado por testes

Para cada linha, escrever primeiro o teste que evidencia a falha. Implementar a transição mínima e repetir o conjunto anterior. Usar processos falsos, arquivos temporários e barreiras controladas para testar concorrência. A demonstração visual é uma fixture, não comprova o comportamento dos provedores.

| ID | Estímulo | Resultado obrigatório |
|---|---|---|
| T01 | Partes com prefixo comum, texto idêntico e diferença após 2 mil caracteres | Somente o ID concluído é reutilizado. Histórico ambíguo pede conferência. |
| T02 | Encerrar o sidecar depois de o CLI terminar e antes/depois de escrever o merge | Um único resultado integrado. O dependente lê a revisão confirmada. Trabalho incerto permanece inspecionável. |
| T03 | Derrubar o processo após gravar o pedido e repetir o envio. Disparar duas retomadas simultâneas | Mesmo ID, um despacho elegível e uma continuação. Outra carga com a chave antiga retorna conflito. |
| T04 | Dois planos na mesma pasta, uma edição manual e uma interrupção durante integração | Nenhuma edição desaparece. O diff atribui autores apenas onde há prova. Conflitos ficam visíveis. |
| T05 | Base falha em A. Depois falham A e B. Em outro caso só a integração falha | B é regressão. O merge falho impede sucesso integral. Um relatório incompleto sinaliza incerteza. |
| T06 | Marcar revisão A, pedir ajuste B e repetir a decisão antiga após reinício | A permanece no histórico. B segue pendente. A decisão antiga não autoriza outra escrita. |
| T07 | Alternar entre dois projetos durante upload, resposta HTTP e reconexão | Texto, anexos, seleção e rolagem ficam na origem. A resposta seleciona somente a execução correlacionada. |
| T08 | Dois ramos simultâneos, duas tentativas do mesmo nível e uma verificação coletiva | A malha não inventa passagem entre ramos. O inspetor e a lista mostram as mesmas evidências. |
| T09 | Abrir 10 mil eventos e um patch com 6 mil linhas, arquivo binário e nome longo | A última mudança é acessível. A interface indica limites e preserva a leitura durante streaming. |
| T10 | Desativar WebGL, usar teclado e zoom, simular um CLI lento e outro ausente | Concluir criação de projeto, revisar diff e localizar cada pendência. |
| T11 | Atualizar uma instalação antiga, interromper a migração e repetir | Contagens e hashes conferem. Nenhum evento reaplicado chama um CLI. |
| T12 | Remetente IPC inesperado, pasta fora do vínculo ou adaptador incapaz de cumprir modo leitura | A operação é recusada antes do despacho e o usuário recebe razão acionável. |

### Linha de base medida em 12/12/2026

Duas execuções de `python -m unittest discover -s tests -q` no ambiente herdado produziram 105 aprovações, quatro falhas e dois erros entre 111 testes. A instrumentação de uma terceira rodada registrou `missing config value GIT_CONFIG_VALUE_0` durante a inicialização do Git. O teste de desfazer passou isoladamente. Com `GIT_CONFIG_COUNT=0` apenas no processo de teste, 110 passaram. A diferença indica sensibilidade à configuração herdada. Investigar a restauração do ambiente entre testes antes de definir uma correção.

O caso restante, [test_plan_dependent_part_waits_and_gets_the_result](../tests/test_e2e.py#L171), exige que os primeiros despachos sejam 1 e 7 nessa ordem. Observou-se o despacho e o resultado de 7 antes do despacho de 1. Usar barreiras para provar que os dois trabalhos independentes podem coexistir e verificar separadamente que o filho só inicia depois do pai integrado. A ordem observada sozinha não determina a causa. T01–12 são testes propostos. Esta revisão não mediu a qualidade dos provedores reais.

## 8. Métricas e sequência de entrega

Os limites de desempenho a seguir são metas propostas. Medir primeiro a versão de referência na mesma máquina, com versão do Windows, GPU, tamanho do projeto, perfil e versão de cada CLI registrados.

| Marco | Entrega | Condição de saída |
|---|---|---|
| M0 · Reprodução | Estabilizar a suíte no Windows e automatizar o caso de retomada por prefixo | Publicar resultados por ambiente e demonstrar T01 falhando antes da correção. |
| M1 · Identidade e recuperação | IDs, recibos, fila persistente, exclusão por pasta, escopo de IPC e migração | T01–04, T11 e T12 passam com reinício real. Zero duplicação nos cenários injetados. |
| M2 · Confiança na revisão | Comparação de testes, decisão por versão, rascunhos e anexos | T05–07 passam. Nenhum anexo cruzado nem aprovação herdada. |
| M3 · Leitura e acessibilidade | Malha por tentativa, diff navegável e modo sem WebGL | T08–10 passam. Em 30 aberturas frias, p95 até a janela interativa abaixo de 2 s. Medir login separadamente. |
| M4 · Eficiência | Comparar agente único, escalada e revisão independente em tarefas reservadas | Publicar sucesso por classe, custo e dispersão. Manter escolha manual quando a evidência for insuficiente. |

**Protocolo de avaliação.** Começar com quatro classes de tarefa, 10 casos por classe e três repetições por estratégia em horários alternados. Usar a mesma base, regras, teto de tempo e critérios de correção. Executar chamadas reais somente em rodada deliberada com orçamento visível. Relatar taxa de solução verificada, aceitação humana entre casos decididos, regressões, p50/p95 de tempo e total de tokens conhecidos dividido por soluções verificadas. Incluir tentativas descartadas no numerador e publicar cobertura da telemetria. Se não houver sucesso, mostrar o total gasto e zero soluções. Separar falha de infraestrutura de falha de solução, mostrando também o resultado global.

**Validação de uso.** Pedir a pessoas que ainda não conhecem o app que conectem um provedor, encontrem uma regressão, identifiquem se o arquivo já mudou e recuperem uma tarefa. Medir conclusão sem ajuda, tempo até a evidência e erros de entendimento. Se uma pessoa confundir revisão com aplicação, revisar o texto e o momento da ação antes de expandir o fluxo.

**Futuro condicionado aos resultados.** Priorizar o editor de estratégias quando duas estratégias internas usarem o mesmo contrato com recuperação. Liberar Arena quando isolamento e custo forem comparáveis. Considerar memória por projeto com origem, validade e revogação quando o manifesto demonstrar repetição relevante. Avaliar outro armazenamento somente após medir contenção local. Um serviço comercial hospedado fica fora deste plano.

## 9. Leituras e decisões derivadas

As experiências publicadas orientam hipóteses. Os testes e os limites acima são propostas próprias para o Neural.

| Leitura | Aplicação e limite |
|---|---|
| [OpenAI · Harness engineering](https://openai.com/index/harness-engineering/) | Conhecimento navegável no repositório e regras verificáveis. Usar um índice curto por projeto e validar mecanicamente as restrições que o core controla. |
| [Anthropic · Effective context engineering for AI agents](https://www.anthropic.com/research/effective-context-engineering-for-ai-agents) | Recuperação contextual e compactação orientam o manifesto de passagem. Preservar decisões e referências ao reduzir o histórico. |
| [AWS · Making retries safe with idempotent APIs](https://aws.amazon.com/builders-library/making-retries-safe-with-idempotent-APIs/) | Ligar a identidade da intenção à resposta recuperável. O recibo local não garante execução única em um CLI externo. |
| [SQLite · Atomic Commit](https://www.sqlite.org/atomiccommit.html) | Delimitar o que pertence à transação. O artigo detalha o modo de rollback journal. O Neural usa WAL e precisa testar a configuração real e a reconciliação do disco. |
| [Microsoft Research · Guidelines for Human-AI Interaction](https://www.microsoft.com/en-us/research/project/guidelines-for-human-ai-interaction/) | Tornar limites, motivos e correções acessíveis. Aplicar à proveniência da revisão e ao pedido de ajuste na etapa correta. |
| [W3C · Status Messages](https://www.w3.org/WAI/WCAG21/Understanding/status-messages) | Comunicar mudanças importantes a tecnologias assistivas mantendo o foco da pessoa. Usar em progresso, cota e conclusão. |
| [Electron · Security](https://www.electronjs.org/docs/latest/tutorial/security) | Delimitar a ponte entre conteúdo, janela e sistema operacional. Validar remetente e argumentos dos manipuladores privilegiados. |
| [Anthropic · Quantifying infrastructure noise in agentic coding evals](https://www.anthropic.com/research/infrastructure-noise) | Repetir medições em condições registradas. Verificar se o aparente ganho do roteador persiste quando cota e ambiente variam. |
| [Why Do Multi-Agent LLM Systems Fail?](https://arxiv.org/abs/2503.13657) | Usar falhas de especificação, coordenação e encerramento como famílias de testes. O estudo não mede o Neural. |
| [Google Research · Towards a Science of Scaling Agent Systems](https://www.research.google/blog/towards-a-science-of-scaling-agent-systems-when-and-why-agent-systems-work/) | Separar tarefas sequenciais e paralelizáveis ao comparar estratégias. Medir o ganho de delegação por classe antes de automatizar a escolha. |
