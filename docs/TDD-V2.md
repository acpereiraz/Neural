# Neural V2 — Interface desktop

**Revisão 0.3 · 11 de dezembro de 2026**
**Estado:** direção visual aprovada em conversa. Os comportamentos e testes descritos abaixo são especificações para implementação. O [TDD principal](TDD.md) documenta a arquitetura do aplicativo Windows, o core Python local e os contratos dos três CLIs.

## 1. Referência visual aprovada

![Conceito aprovado da Neural V2 em tema grafite. À esquerda, conversas do projeto Atlas. No centro, a tarefa Corrigir busca vazia e as contribuições de Gemini, Codex e Claude. À direita, a revisão de src/busca.ts, quatro testes e as ações Aplicar alteração e Pedir ajuste.](assets/neural-v2-revisao.png)

*Figura 1 — Tela de revisão de uma alteração, com a conversa e a evidência visíveis ao mesmo tempo. A imagem é um mockup. Os horários, o código, a revisão e os resultados de teste ilustram o fluxo.*

A direção aprovada combina três painéis, superfícies grafite, hierarquia tipográfica discreta e uma ação principal em lilás. O centro conta o que aconteceu. A direita permite conferir o resultado e decidir. A identidade de cada IA aparece junto à sua contribuição. A ordem e a quantidade de agentes acompanham a estratégia executada.

## 2. Anatomia da janela

| Região | Conteúdo e interação esperados |
|---|---|
| Barra superior | Marca Neural V2, caminho do projeto ativo, branch quando disponível e controles nativos da janela. No exemplo, “Atlas” e “main” situam a revisão. O inspetor identifica separadamente a revisão exata do patch. |
| Navegação esquerda | “Nova conversa” abre um rascunho no projeto atual. “Atividade” mostra decisões pendentes e leva à execução correspondente. A conversa selecionada permanece destacada. O rodapé reúne Configurações e o estado da conexão com o core local. |
| Conversa central | Título da tarefa, estado em texto, pedido original e linha do tempo das contribuições. Cada entrada identifica provedor, horário e resultado observável da etapa. A linha “Alteração pronta para revisão” abre o artefato da tentativa que a produziu. |
| Composer | Texto multilinha, anexos, estratégia e envio. Preservar rascunho por conversa. Repetir um envio cuja resposta se perdeu usa a chave original. Uma nova intenção recebe outra chave, conforme M-07 do TDD principal. |
| Inspetor direito | “Diff”, “Testes” e “Plano” compartilham execução e tentativa selecionadas. A aba Diff mostra arquivo, revisão, linhas removidas e adicionadas. A aba Testes identifica comando, revisão e resultado. A aba Plano mostra dependências e partes pendentes. |
| Ações de revisão | “Aplicar alteração” atua sobre o patch exibido. Com vários arquivos, informar escopo e quantidade. “Pedir ajuste” permite escrever o motivo e vinculá-lo à revisão examinada. Manter as duas ações acessíveis em diffs longos. |

## 3. Fluxo de referência

1. No projeto Atlas, a pessoa envia “Ao limpar a busca, mostre todos os arquivos”. O core registra a execução e a janela passa a mostrar seu estado.
2. Na estratégia ilustrada, Gemini identifica a causa, Codex produz o patch e Claude revisa a alteração. Cada passagem aponta para a tentativa e para as evidências registradas. Uma etapa sem informação de progresso exibe o último estado conhecido.
3. Ao concluir a verificação, o core registra o patch, sua revisão e os resultados. A conversa mostra “Aguardando aprovação”. Abrir “Alteração pronta para revisão” exibe a alteração de `src/busca.ts` e os quatro cenários da figura.
4. Ao aplicar, a janela envia a identidade da revisão exibida e aguarda confirmação do core. Se o patch mudou, a janela mantém a nova revisão disponível para leitura e pede nova decisão. Se houver edição local sobreposta, abre o conflito e preserva o trabalho da pessoa.
5. Ao pedir ajuste, a observação fica ligada à revisão anterior. Quando chega outra tentativa, o histórico preserva o que foi revisado, o que mudou e quais testes rodaram novamente.

## 4. Integração com o core

O renderer consome o snapshot da execução e os eventos numerados via HTTP/SSE local. A seleção de aba, a largura dos painéis, a posição de leitura e o rascunho pertencem à interface. O estado da execução, a tentativa aceita, as permissões e os resultados de verificação vêm do sidecar. Os contratos completos estão nas seções 5.13 a 5.15 do [TDD principal](TDD.md).

| Situação | Resposta da interface |
|---|---|
| Core desconectado | Identificar a desconexão, preservar rascunho e última evidência visível e suspender ações que exigem confirmação. Na reconexão, atualizar o estado antes de habilitar a revisão. |
| CLI indisponível ou sem cota | Indicar qual provedor e qual etapa aguardam. Oferecer outra IA apenas quando a estratégia e as permissões forem compatíveis. |
| Resultado parcial ou falha | Mostrar o requisito pendente e o teste associado. Diferenciar regressão nova de falha já presente na revisão base. |
| Evento duplicado ou tardio | Atualizar a entrada identificada pela execução e tentativa. Uma resposta antiga não pode reabrir um botão de aprovação nem substituir um diff mais recente. |
| Execução em segundo plano | Atualizar Atividade sem tomar foco. Ao abrir a pendência, selecionar a conversa e a evidência correspondentes. |

## 5. Apresentação e acessibilidade

Usar o mockup para orientar composição, contraste relativo e destaque da ação primária. Implementar os valores por tokens semânticos para fundo, superfície, texto, seleção, foco e estado. Manter o lilás do botão principal e da aba ativa no tema grafite. Provedores têm identificação textual. Adições e remoções usam sinais e cor. Código e revisões usam fonte monoespaçada.

Em janela ampla, manter conversa e revisão lado a lado. Com menos espaço, recolher a navegação e, quando necessário, abrir a revisão em largura integral com diff unificado. “Voltar à conversa” restaura foco e posição de leitura. O tema claro, o alto contraste e os detalhes de dimensionamento seguem a seção 6.7 do TDD principal. A validação visual dessas variantes fica registrada separadamente da aprovação do mockup grafite.

Permitir por teclado abrir Atividade, escolher a pendência, alternar abas, examinar testes, pedir ajuste ou aplicar. O leitor de tela anuncia mudanças de etapa e decisões pendentes. A chegada de texto em streaming preserva a posição de quem está lendo uma mensagem anterior.

## 6. Critérios de aceite

| ID | Cenário de teste | Resultado esperado |
|---|---|---|
| V2-01 | Reproduzir a figura com fixture local e três CLIs falsos | Projeto, conversa, três contribuições, arquivo, revisão, quatro testes e ação principal pertencem à mesma execução. |
| V2-02 | Abrir uma pendência em Atividade enquanto outra conversa contém um rascunho | A revisão correta é exibida. Ao voltar, rascunho, foco e posição de leitura são recuperados. |
| V2-03 | Trocar o patch após abrir a revisão e tentar aprovar | O core rejeita a decisão antiga. A janela mostra a revisão atual e aguarda novo aceite. |
| V2-04 | Desconectar o renderer durante a revisão e entregar eventos repetidos ao reconectar | A linha do tempo não duplica etapas. O estado e as ações correspondem ao snapshot atualizado. |
| V2-05 | Percorrer a revisão usando apenas teclado, em janela estreita e com zoom | Arquivo, testes e ações ficam acessíveis. Fechar a revisão restaura o foco ao ponto de origem. |
| V2-06 | Comparar capturas da fixture em tema claro e escuro, a 1024 e 1440 px lógicos | Rótulos permanecem legíveis, os controles não se sobrepõem e o patch pode ser revisado em ambas as larguras. |

## 7. Histórico e próximas validações

| Data | Revisão | Decisão ou evidência |
|---|---|---|
| 2026-12-11 | 0.1 | Direção visual da tela de revisão aprovada pelo usuário. Figura 1 incorporada como referência da V2. |
| 2026-12-11 | 0.2 | Três estudos do painel Cérebro arquivados para comparação. A escolha visual do painel está em aberto. |
| 2026-12-11 | 0.3 | Aprovada a malha neural com o percurso de execução integrado. A Figura 2 passa a ser a referência visual do painel Cérebro. |

Na próxima revisão, registrar a primeira captura do renderer com a fixture V2-01, a comparação com a Figura 1 e os resultados dos testes executados. Manter as capturas seguintes com nomes próprios para preservar a referência aprovada. As próximas superfícies a detalhar são Atividade, revisão em janela estreita e tema claro.

## 8. Painel Cérebro — direção visual aprovada

![Painel Cérebro da Neural V2. Uma trilha iluminada atravessa a malha e conecta Orquestrador, Neon, Astra e Sonnet. O inspetor mostra a revisão de Sonnet.](assets/neural-v2-cerebro-malha.png)

*Figura 2 — Mockup aprovado da vista “Execução atual”.*

As setas sobre a malha mostram a ordem das passagens de trabalho. No exemplo, Neon escalou a tarefa, Astra implementou a alteração e Sonnet está revisando. Cada etapa combina um sinal visual com um rótulo textual. Os nós vazados identificam os agentes disponíveis que ficaram fora do percurso.

O nó selecionado recebe um anel de foco. O inspetor vincula esse agente à etapa anterior, ao arquivo em revisão e ao resultado dos testes. Na figura, Sonnet recebeu o trabalho de Astra e a ação “Ver diff” leva à alteração de `src/busca.ts`. Os nomes e estados ilustram uma execução específica.

### Estudos anteriores

Os três conceitos mostram o mesmo instante da tarefa “Corrigir busca vazia” para permitir uma comparação direta. Gemini concluiu o diagnóstico, Codex ajustou o filtro e Claude revisa o arquivo. O inspetor identifica a evidência da etapa selecionada.

| Conceito | Leitura proposta |
|---|---|
| [Cérebro 3D](assets/neural-v2-cerebro-3d.png) | Uma trilha iluminada conecta as três regiões de uma malha cerebral. |
| [Núcleo orbital](assets/neural-v2-orbital.png) | Cada agente ocupa um ponto em uma órbita. O anel duplo destaca quem está com a tarefa. |
| [Trilhas de execução](assets/neural-v2-trilhas.png) | O tempo avança da esquerda para a direita. A mudança de linha indica a passagem de trabalho entre agentes. O seletor deve indicar 2D nessa vista. |
