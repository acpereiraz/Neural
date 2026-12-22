<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
  <img src="docs/assets/logo-light.svg" alt="Neural" width="320">
</picture>

**Três IAs, um cérebro só, nenhuma chave de API.**

Gemini, ChatGPT e Claude trabalhando como uma equipe, pagos pelas assinaturas que você já tem.

[![Licença MIT](https://img.shields.io/badge/licen%C3%A7a-MIT-blue)](LICENSE)
[![Python 3.10+](https://img.shields.io/badge/python-3.10%2B-3776AB)](https://www.python.org/)
[![Zero dependências](https://img.shields.io/badge/depend%C3%AAncias-zero%20(stdlib)-success)](neural.py)
[![Gemini × ChatGPT × Claude](https://img.shields.io/badge/Gemini%20%C3%97%20ChatGPT%20%C3%97%20Claude-um%20c%C3%A9rebro-8A2BE2)](#como-funciona)
[![Testes](https://img.shields.io/badge/testes-140%20passando-brightgreen)](tests/)

[English](README.md) · **Português**

[Números](#o-que-medimos) · [Como funciona](#como-funciona) · [Instalação](#instalação) · [Comandos](#comandos) · [FAQ](#faq) · [Limites](#limites-honestos)

</div>

<!-- TODO: docs/live.gif -->

---

## Capturas de tela

O app desktop, com uma execução de demonstração. O Gemini classificou a tarefa e escalou, e o Codex e o Claude terminaram.

![Conversa com o diff e os testes](docs/screenshots/conversation.png)

| O Cérebro: o caminho de cada tarefa | Configurações: esforço por agente |
|---|---|
| ![Cérebro com a rota ativa](docs/screenshots/brain.png) | ![Configurações, agentes e modelos](docs/screenshots/settings.png) |

---

## O que medimos

Antes da lista de recursos, os números. Todos foram medidos numa única máquina, com os CLIs reais, e servem
como ordem de grandeza, não como benchmark.

**1. Cada chamada de CLI tem um pedágio fixo.** Custo só para responder `pong`:

| CLI / modelo | Tokens por chamada | Observação |
|---|---:|---|
| Claude Haiku (`claude -p`) | 23.089 | 23.040 são o prompt de sistema do Claude Code (em cache por 1 h) |
| Gemini Hydrogen (`agy`) | 10.055 | |
| ChatGPT Sol (`codex exec`, esforço low) | 4.237 – 6.587 | medido com `gpt-6.2-sol` em esforço low |

A lição que guiou o projeto inteiro: **a economia está em fazer menos chamadas**, não em espremer o prompt.

**2. Classificar custa pouco e às vezes custa zero.** ~10,4 mil tokens e ~4,5 s por tarefa no Hydrogen.
A mesma tarefa de novo cai no cache e custa **0**.

**3. A rubrica acerta o tamanho do problema.** Classificação real de 6 tarefas:

| Tarefa | Nível | Quem pega |
|---|:---:|---|
| Listar os arquivos `.py` | 1 | Gemini Hydrogen |
| Renomear a variável `x` em `utils.py` | 1 | Gemini Hydrogen |
| Script que transforma CSV em gráfico de barras | 2 | Gemini Carbon |
| Autenticação JWT numa API Flask existente, com testes | 5 | ChatGPT Sol |
| Monólito Django → microsserviços com filas e observabilidade | 7 | Claude Haiku |
| Compilador de uma linguagem nova, com otimizador e GC | 9 | Claude Opus |

**4. Sem triagem, o custo some.** Uma tarefa trivial com `--strategy economia` foi direto para o Gemini
Hydrogen, respondeu em ~5 s com 10.207 tokens e **nenhum custo de triagem**. Em outra execução, com o `agy`
fora do PATH, o Neural pulou o Gemini (status `missing`) e o ChatGPT Terra respondeu em ~4 s com 4.513 tokens.

**5. Escalonamento com teto.** No máximo **4 tentativas** por tarefa. Um desenho anterior podia chegar a 8.

**6. Timeout que de fato mata.** No Windows, matar só o shim `.cmd` do npm deixava o `node` vivo, editando
arquivos e segurando o pipe. O código antigo travava **30 s**; agora mata a árvore de processos em **~2 s**.

> **O que ainda não medimos:** a economia ponta a ponta contra um baseline (por exemplo, "mandar tudo para o
> Opus"). Não existe esse número, então não vamos inventar uma porcentagem.

---

## Por que existe

Você paga Google, ChatGPT Plus e Claude Pro. Na prática, usa um por vez: abre três terminais, cola a mesma
tarefa, e gasta o Opus para renomear uma variável porque era a aba que estava aberta.

O Neural é o colega que olha a tarefa, decide quem deve fazê-la e só chama o caro quando o barato não dá conta.

| Antes | Com o Neural |
|---|---|
| Você escolhe a IA no chute | O orquestrador dá uma nota de 1 a 9 com uma rubrica |
| Opus para listar arquivos | Hydrogen para listar arquivos, Opus para o compilador |
| Falhou? Você copia o erro para outra IA | A tarefa sobe sozinha, levando só o motivo da falha |
| Cota do Claude acabou no meio da tarde | A IA sem cota é pulada e fica em pausa, sem gastar chamada |
| Uma tarefa por vez | Várias em paralelo, ou uma grande dividida em partes |
| Chave de API, créditos, fatura surpresa | Os CLIs oficiais, logados na sua conta de assinatura |

---

## Como funciona

```mermaid
flowchart TD
    T["Tarefa"] --> C{"Cache de classificação?"}
    C -- "sim (0 tokens)" --> L["Nível 1-9"]
    C -- "não" --> O["Orquestrador: Gemini Hydrogen + rubrica.md"]
    O --> L
    L -->|"1-3"| A["ANJO · Gemini<br/>Hydrogen · Carbon · Neon"]
    L -->|"4-6"| R["ARCANJO · ChatGPT<br/>Terra · Sol · Astra"]
    L -->|"7-9"| S["SERAFIM · Claude<br/>Haiku · Sonnet · Opus"]
    A -- "falhou, vazio ou ESCALAR:" --> R
    R -- "falhou, vazio ou ESCALAR:" --> S
    S -- "Haiku ou Sonnet falhou" --> X["Opus: última chance"]
    A & R & S & X --> OK["Resposta"]
```

**Classificação.** O orquestrador é o modelo mais barato (Gemini Hydrogen). Ele lê [`rubrica.md`](rubrica.md)
e devolve `{"level": N}`. Roda fora do seu projeto, para não sair lendo arquivos à toa. Se não responder
nada aproveitável, a tarefa vai para o nível 5 e o escalonamento corrige se precisar.

**Os nove agentes.** Três tiers, três forças cada:

| Nível | Tier | IA | Agente | Modelo / ajuste |
|:---:|---|---|---|---|
| 1 | Anjo | Gemini | Hydrogen | `gemini-4-hydrogen-low` |
| 2 | Anjo | Gemini | Carbon | `gemini-4-carbon-medium` |
| 3 | Anjo | Gemini | Neon | `gemini-4-neon-high` |
| 4 | Arcanjo | ChatGPT | Terra | `gpt-6.1-terra`, esforço low |
| 5 | Arcanjo | ChatGPT | Sol | `gpt-6.2-sol`, esforço medium |
| 6 | Arcanjo | ChatGPT | Astra | `gpt-6.2-astra`, esforço high |
| 7 | Serafim | Claude | Haiku | `--model haiku` |
| 8 | Serafim | Claude | Sonnet | `--model sonnet` |
| 9 | Serafim | Claude | Opus | `--model opus` |

**Escalonamento na mesma força.** Se o agente falha, devolve vazio ou responde `ESCALAR: <motivo>`, a tarefa
pula para a **próxima IA com a mesma força**: Carbon → Sol → Sonnet (e Neon → Astra → Opus). No Claude, a última chance é o
Opus. A próxima IA recebe só o motivo da falha, não a saída inteira: não refaz o diagnóstico nem paga por ele.

**Falha de infraestrutura não é culpa da tarefa.** Cota esgotada, login faltando ou CLI ausente: o Neural pula
aquela IA sem repassar o erro como "motivo". Em caso de cota, a IA fica em pausa por `quota_cooldown_minutes`
(30 por padrão), e as próximas execuções nem tentam chamá-la.

**Idioma.** Os agentes respondem no idioma em que a tarefa foi escrita.

**O que vai no prompt de cada agente,** nesta ordem: as skills ligadas, o trecho relevante do mapa do projeto
(se houver graphify), a regra da equipe (`ESCALAR:`), a tarefa e, se for o caso, o motivo da falha anterior.

### Modelos de orquestração

O `strategy` define *como* a equipe trabalha numa tarefa. Escolha no `config.json` (`strategy`), na linha de
comando (`--strategy NOME`), no seletor do chat ou na aba Configurações. Os modelos ficam em `strategies`:

| Modelo | O que faz |
|---|---|
| `hierarquia` (padrão) | O original: nota de 1 a 9, IA certa, sobe se falhar |
| `economia` | Começa sempre no Hydrogen, sem triagem: não paga a classificação |
| `dupla` | O executor faz e o Claude Sonnet revisa, corrige e roda os testes |
| `ataque-defesa` | O construtor faz, o atacante (Sol) tenta quebrar, o defensor (Sonnet) corrige |
| `conselho` | Carbon + Sol + Sonnet respondem em paralelo, sem editar; o Opus julga. É o mais caro |

Cada etapa recebe o resultado da anterior, e a execução para na primeira etapa que falhar. Para criar o seu,
adicione em `strategies` (ou pela aba Configurações; o JSON é validado antes de salvar). Cada etapa tem
`name`, `level` (1-9 ou `"auto"`) ou `levels` (lista, para rodar em paralelo) e, opcionalmente, `role`:

```json
"revisao-dupla": {
  "description": "Gemini faz, Claude revisa.",
  "steps": [
    { "name": "Executor", "level": 2 },
    { "name": "Revisor", "level": 8, "role": "REVISOR. Corrija bugs e rode os testes." }
  ]
}
```

```bash
python neural.py "refatore utils.py" --strategy dupla
```

### Multitarefa

```bash
# três tarefas, cada uma classificada e roteada para a sua IA, ao mesmo tempo
python neural.py "documente utils.py" "crie testes para parser.py" "revise o README"

# uma tarefa grande: o orquestrador divide em subtarefas independentes e roda em paralelo
python neural.py --plan "adicione login, recuperação de senha e página de perfil"
```

Até `max_parallel` execuções rodam juntas (3 por padrão); o resto espera na fila. No `--plan`, o
orquestrador gera no máximo `plan_max_subtasks` partes que não mexem nos mesmos arquivos.

### Skills

Arquivos `SKILL.md` injetados nas três IAs, para que todas sigam as mesmas regras.

- **`neural-core`** vem ligada: direto ao ponto, menor mudança completa, rodar os testes antes de dizer
  "terminei", fechar com uma linha sobre o que ficou de fora.
- **O hub** ([`skills/hub.json`](skills/hub.json)) traz uma curadoria: ponytail, regras e verification-loop do
  ECC, skills do mattpocock (TDD, diagnóstico de bugs, code review e outras), `impeccable` (pbakaus,
  Apache-2.0), `security-audit` (Cloudflare, MIT), `hallmark` (Nutlope, MIT) e `anatomy` (wheresryan22, MIT):
  19 entradas no total. **`security-audit`, `hallmark` e `anatomy` são grandes e custam muitos tokens por
  chamada**; a página avisa antes de você ligar.
- Na aba Skills da live view você instala qualquer `SKILL.md` por URL do GitHub. Ela chega **desligada**, e a
  página mostra quantos tokens ela custa por chamada antes de você ligar.

### graphify (opcional)

Se o projeto tem uma pasta `graphify-out/`, o Neural consulta o grafo e injeta **só o trecho relevante** do
mapa do projeto (até `graphify_max_chars`). O agente explora menos e gasta menos. Sem graphify, nada muda.

```bash
uv tool install graphifyy
```

### Live view

```bash
python neural.py --serve        # abre em http://127.0.0.1:8765
```

Um painel de controle com o cérebro 3D ao fundo. O design segue a skill impeccable: contido, sem cara de
template de IA, com efeitos sutis (e respeito a `prefers-reduced-motion`).

- **Números no topo:** tokens gastos, tokens economizados, execuções, sucesso e agentes ativos. Vêm só do
  `neural.db`: a Demo nunca entra na conta.
- **Equipes:** um cartão por IA, com a tarefa que cada agente está fazendo agora.
- **Execuções:** a lista de runs, com sub-runs paralelos e de plano.
- **Chat:** mande tarefas escolhendo o modo (uma tarefa, plano ou várias), o modelo de orquestração, o nível
  e a pasta do projeto.
- **Abas:** Ao vivo, Estatísticas, Configurações e Skills.
- **Idiomas:** Português, English e Español, detectado automaticamente, com seletor no cabeçalho.
- **Demo:** simula uma execução sem gastar cota.
- **H:** modo foco, esconde os painéis e deixa só o cérebro.

O three.js vem de CDN: a página precisa de internet na primeira carga.

---

## Instalação

Requisitos: **Python 3.10+** e pelo menos uma das assinaturas. Sem o Gemini, a classificação cai no nível 5
e o resto funciona.

### 1. Os três CLIs

**Windows (PowerShell)**

```powershell
irm https://antigravity.google/cli/install.ps1 | iex   # Gemini (Antigravity CLI: agy)
npm install -g @openai/codex                           # ChatGPT (precisa de Node.js)
irm https://claude.ai/install.ps1 | iex                # Claude Code
```

**macOS / Linux**

```bash
curl -fsSL https://antigravity.google/cli/install.sh | bash
npm install -g @openai/codex
curl -fsSL https://claude.ai/install.sh | bash
```

### 2. Login com a assinatura, não com chave

| IA | Comando | Conta |
|---|---|---|
| Gemini | `agy` | sua conta Google |
| ChatGPT | `codex login` | "Sign in with ChatGPT" |
| Claude | `claude auth login` | Pro ou Max |

> O Gemini entra pelo Antigravity CLI porque o Gemini CLI não aceita mais contas individuais.

### 3. Clonar e conferir

```bash
git clone https://github.com/acpereiraz/neural
cd neural
python neural.py --doctor
```

O `--doctor` confere, IA por IA, se o CLI está instalado e logado, e diz o comando de login do que faltar.

### 4. App para Windows (opcional)

A interface com o Cérebro 3D, a revisão de alterações e as Configurações roda num app Electron (precisa de Node.js):

```powershell
npm install
npm start          # abre o app a partir do código
npm run dist       # gera dist/Neural Setup 0.3.1.exe
```

O instalador não é assinado, então o Windows pode avisar na primeira execução.

---

### 5. App nativo em Rust (prévia)

`native/` contém o app, o núcleo e a linha de comando reescritos em Rust. Mostra a mesma interface do Electron pelo WebView2 do Windows. Dispensa Python e Electron e usa um perfil próprio. Execute `native/package.ps1` para gerar o pacote portátil. Veja em [docs/RUST-NATIVE.md](docs/RUST-NATIVE.md) o que foi testado e os limites conhecidos.

## Comandos

| Comando | O que faz |
|---|---|
| `python neural.py "tarefa"` | Classifica, roteia e resolve na pasta atual |
| `python neural.py "tarefa" --cwd C:\projeto` | Os agentes leem e editam arquivos nessa pasta |
| `python neural.py "tarefa" --level 7` | Pula a classificação (uma chamada a menos) |
| `python neural.py "t1" "t2" "t3"` | Várias tarefas em paralelo |
| `python neural.py --plan "tarefa grande"` | Divide em subtarefas independentes e roda em paralelo |
| `python neural.py "tarefa" --strategy dupla` | Escolhe o modelo de orquestração |
| `python neural.py --serve [--port 8765]` | Live view com chat |
| `python neural.py --doctor` | Instalação e login dos 3 CLIs (o e-mail aparece mascarado) |
| `npm run test:desktop` | Teste isolado do Electron com 10 mil eventos, sem tarefas nos provedores |
| `python neural.py --backup-to DEST` | Exporta o perfil local sem execuções pendentes para uma pasta nova |
| `python neural.py --restore BACKUP DEST` | Confere os arquivos exportados e restaura em uma pasta nova |
| `python neural.py --stats` | Tokens por IA, taxa de sucesso, níveis, economia, gasto por dia |
| `python -m unittest discover -s tests` | 140 testes com um CLI falso, sem gastar cota |

O código de saída é `0` quando resolve e `1` quando todas as tentativas falham.

---

## Recuperação do perfil e verificação

Feche o Neural e defina `NEURAL_HOME` como a pasta do perfil que contém `neural.db` antes de usar os comandos de backup. Por padrão, o CLI usa a pasta do repositório. Escolha um destino fora do perfil. Proteja as exportações, pois contêm pedidos, anexos, preferências, configurações e snapshots do Git. A restauração confere os hashes SHA-256 e a integridade do SQLite. O perfil original e os arquivos do projeto permanecem intactos. Caminhos absolutos de conversas antigas continuam apontando para os locais originais.

Para resultados estruturados, configure `verify_cmd` com um comando como `pytest --junitxml="{junit}"`. O Neural substitui o marcador pelo caminho de um relatório temporário e compara os testes antes e depois de cada tentativa. Se um teste ativo desaparecer ou for ignorado, a verificação falha. Marcar uma revisão como revisada registra a decisão. As mudanças já estão na pasta.

`prompt_max_chars` limita o tamanho do pedido enviado ao agente executor. Zero desativa o limite. Quando falta espaço, o Neural omite primeiro o mapa opcional do projeto. Se as instruções obrigatórias ainda excederem o limite, pede a divisão da tarefa. A checagem do CLI verifica os argumentos anunciados. O provedor continua responsável por aplicar as permissões.

## Saldo dos planos

Clique em **Saldo dos planos**, acima de **Core local**. Cada barra mostra quanto resta na janela com menor saldo informado. Abra o painel para comparar grupos de modelos, janelas e horários locais de renovação. Amarelo indica até 30% disponíveis e vermelho até 10%. São alertas visuais do Neural. A pausa local após uma falha de cota tem duração independente.

Com a janela visível, o Neural consulta [Agy](https://antigravity.google/docs/cli/commands/usage/) e [Codex](https://developers.openai.com/codex/app-server/) a cada minuto. No Windows, o Neural abre um console privado e oculto do Claude Code ao exibir o painel pela primeira vez e a cada cinco minutos enquanto o app está visível. Executa o [comando local /usage](https://code.claude.com/docs/en/commands), fecha o painel e lê os dados da StatusLine. A consulta só confirma o comando quando reconhece a opção no menu em inglês. Se o CLI pedir login ou confirmação de pasta, a consulta para sem aceitar nada. O Neural continua lendo a última amostra válida. O traço indica dado indisponível. Os tokens conhecidos das últimas 24 horas incluem todos os projetos locais. A fração de verificadas conta tentativas com teste aprovado e execução concluída com sucesso. O saldo vem da conta e inclui uso externo.

**Distribuição automática.** O Neural compara as janelas aplicáveis de cada IA antes de distribuir o trabalho. A reserva desejada vai de 40% no começo da janela até 5% perto da renovação. Sem horário ou duração, usa 22,5%. Vale a menor margem entre saldo e reserva. Por exemplo, 15% com dez minutos restantes numa janela de cinco horas é confortável, mas 15% com seis dias restantes na semana pode desviar a tarefa. A reserva é uma preferência. Uma tarefa longa ainda pode esgotar a cota.

O roteamento mantém o nível de complexidade ou sobe na hierarquia, desconta carga simultânea e explica trocas na conversa. Um saldo confirmado de 0% exclui a IA da seleção automática. Sem alternativa elegível, a execução termina com aviso de cota. Leituras vencidas ou ausentes mantêm a ordem normal. Níveis explícitos e sessões retomadas não são redistribuídos pelo saldo. No terminal, o Claude depende da última leitura local da StatusLine.

**StatusLine opcional.** Para atualizar as janelas de 5 horas e 7 dias também durante suas sessões interativas, adapte o trecho abaixo no [statusLine do Claude Code](https://code.claude.com/docs/en/statusline), usando o caminho absoluto do script. Se já usa outra barra, preserve o comando existente e encaminhe uma cópia do JSON de entrada ao script.

```json
{
  "statusLine": {
    "type": "command",
    "command": "python \"D:/Projects/Neural/plan_usage.py\""
  }
}
```

O script grava apenas limites normalizados e horário em `~/.neural/claude-limits.json`. Os percentuais expiram após 15 minutos. Use a mesma conta no terminal e no Neural. O exemplo pressupõe que `python` esteja no PATH.

## Configuração

`config.json` traz os padrões. O que você muda pela página vai para `config.local.json` (fora do git), e só
são aceitas chaves que já existem no padrão, com o mesmo tipo.

| Chave | Padrão | Para quê |
|---|---|---|
| `timeout_seconds` | `1800` | Tempo máximo de cada agente |
| `classify_timeout_seconds` | `120` | Tempo máximo da classificação e do plano |
| `max_parallel` | `3` | Execuções simultâneas |
| `plan_max_subtasks` | `4` | Máximo de partes no `--plan` |
| `cache_classification` | `true` | Reaproveita a nota de tarefas repetidas |
| `quota_cooldown_minutes` | `30` | Pausa de uma IA que estourou a cota |
| `graphify` / `graphify_max_chars` | `true` / `2000` | Mapa do projeto no prompt e seu tamanho máximo |
| `skills` | `["neural-core"]` | Skills ligadas |
| `strategy` / `strategies` | `hierarquia` / ver arquivo | Modelo de orquestração ativo e os disponíveis |
| `tiers[].agents[].args` | ver arquivo | Modelo e flags de cada um dos 9 agentes |

Quer outro critério de nota? Edite [`rubrica.md`](rubrica.md). Ela é texto puro.

---

## Segurança

- **Sem cobrança por API.** Antes de chamar os CLIs, o Neural remove do ambiente as variáveis que fariam
  algum deles cobrar por API, Vertex ou proxy: `ANTHROPIC_*`, `OPENAI_*`, `GEMINI_API_KEY`, `GOOGLE_API_KEY`,
  `GOOGLE_CLOUD_*` e afins.
- **Servidor só local.** A live view escuta em `127.0.0.1`. Todo `POST` exige um token por sessão embutido na
  página e um `Host` local: outro site aberto no seu navegador não consegue mandar tarefas.
- **Skills só do GitHub.** A instalação aceita apenas `github.com/.../blob/...` ou `raw.githubusercontent.com`,
  com nome validado e limite de tamanho.
- **Seu texto fica em casa.** `neural.db` contém o texto das tarefas e está no `.gitignore`. Não publique.

Permissões dos agentes: Gemini e Claude editam arquivos sem pedir confirmação; o Codex roda comandos dentro
do sandbox `workspace-write`. Use `--cwd` num repositório git limpo, para revisar e desfazer o que mudarem.

---

## Limites honestos

- **A classificação não é de graça.** Sem cache e sem `--level`, cada tarefa paga ~10,4 mil tokens a mais.
  Para uma tarefa trivial e única, ir direto num CLI sai mais barato.
- **Escalar custa.** Cada degrau é uma chamada nova, com o pedágio fixo da tabela lá em cima.
- **A nota é a opinião de um modelo.** O Hydrogen pode errar o nível. O escalonamento conserta para cima;
  para baixo, ninguém conserta, e você paga um Claude onde bastava um Gemini.
- **`--plan` não junta as partes.** As respostas voltam lado a lado. Se o orquestrador dividir mal, duas
  partes podem precisar uma da outra.
- **Nomes de modelo e flags de CLI mudam.** Quando mudarem, o conserto é no `config.json`, não no código.
- **No Windows, o prompt do `agy` vai como argumento**, limitado a ~32 mil caracteres.
- **A live view precisa de internet** para baixar o three.js uma vez.
- **Os termos de uso de cada plano continuam valendo.** O Neural só chama os CLIs oficiais; ele não amplia
  a cota de ninguém.

---

## FAQ

**`agy` não encontrado logo após instalar?**
Abra um terminal novo: o PATH só é atualizado em sessões novas. Confira com `python neural.py --doctor`.

**Preciso das três assinaturas?**
Não. Com uma só, o Neural roteia, escala até onde dá e pula o resto. Fica menos "equipe" e mais "um
funcionário com um gerente", mas funciona.

**Por que o orquestrador é o Gemini mais fraco?**
Porque ele só precisa dar uma nota de 1 a 9. Pagar Opus para isso seria contratar um cirurgião para
medir a febre.

**O Claude não fica ofendido de ser o último?**
Ele é o último porque é o mais caro e a cota mais escassa, não por falta de talento. Pense nele como o
especialista que só atende com encaminhamento.

**E se as três IAs estiverem sem cota?**
O Neural responde "todas as IAs restantes estão sem cota no momento" e sai com código 1. Ele organiza o
trabalho; milagre ainda não está no roadmap.

**Os testes gastam minha cota?**
Não. Os 140 testes usam `tests/fake_cli.py`, um CLI falso que finge ser cada IA, inclusive quando ela
trava, estoura a cota ou deixa um processo neto segurando o pipe.

**Posso trocar os modelos?**
Sim: `tiers[].agents[].args` no `config.json`. Só não chame o Haiku de Opus; a live view não vai perceber,
mas a sua fatura de cota vai.

**Por que não usar as APIs, que são mais simples?**
Porque API cobra por token, e você já paga uma mensalidade. O Neural existe para usar o que já está pago.

---

## Anatomia

```
neural.py          orquestrador, CLI, servidor da live view (um arquivo, só stdlib)
view.html          o painel ao vivo, o cérebro 3D e o chat (three.js via CDN)
rubrica.md         critério de nota 1-9 do orquestrador
config.json        CLIs, 9 agentes, modelos de orquestração, timeouts e padrões
skills/            neural-core + hub.json com a curadoria
tests/             140 testes e o CLI falso
```

Cada passo vira uma linha na tabela `events` do `neural.db` (`task` → `classified` → `dispatch` → `result` … → `run_end`), que
alimenta a live view e o `--stats`.

## Roteiro

O que falta, as ideias e o plano até o app instalável para Windows (Electron) estão no [documento de design técnico](docs/TDD.md).

## Licença

[MIT](LICENSE).
