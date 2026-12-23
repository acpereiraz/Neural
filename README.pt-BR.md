<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
  <img src="docs/assets/logo-light.svg" alt="Neural" width="320">
</picture>

**Três IAs, um cérebro só, nenhuma chave de API.**

Gemini, ChatGPT e Claude trabalhando como uma equipe, pagos pelas assinaturas que você já tem.

[![Licença MIT](https://img.shields.io/badge/licen%C3%A7a-MIT-blue)](LICENSE)
[![Feito em Rust](https://img.shields.io/badge/feito%20em-Rust-CE422B)](native/)
[![Windows x64](https://img.shields.io/badge/plataforma-Windows%20x64-0078D4)](#instalação)
[![Gemini × ChatGPT × Claude](https://img.shields.io/badge/Gemini%20%C3%97%20ChatGPT%20%C3%97%20Claude-um%20c%C3%A9rebro-8A2BE2)](#como-funciona)
[![Testes](https://img.shields.io/badge/testes-51%20passando-brightgreen)](native/tests/)

**O Neural agora é um app nativo em Rust.** Um executável de 11 MB para o app e outro para a linha de comando, sem Python, Node.js nem Electron. [O que mudou](#feito-em-rust)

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

**2. Classificar custa pouco e às vezes custa zero.** Cerca de 16 mil tokens por tarefa no Luna, a maioria em
cache: por volta de US$ 0,0004 a preço de API. A mesma tarefa de novo cai no cache e custa **0**.

**3. A rubrica acerta o tamanho do problema.** Classificação real de 6 tarefas, com o mesmo nível em duas rodadas:

| Tarefa | Nível | Quem pega |
|---|:---:|---|
| Listar os arquivos `.py` | 1 | ChatGPT Luna |
| Renomear uma variável em `utils.py` | 2 | ChatGPT Terra |
| Script que transforma CSV em gráfico de barras | 2 | ChatGPT Terra |
| Autenticação JWT numa API Flask existente, com testes | 3 | ChatGPT Sol |
| Monólito Django → microsserviços com filas e observabilidade | 9 | Claude Opus |
| Compilador de uma linguagem nova, com otimizador e GC | 9 | Claude Opus |

**4. Custa menos que usar um modelo forte para tudo, mas nem sempre gasta menos tokens.** Rodamos 12 tarefas
pequenas em Python com verificação oculta, de uma pergunta a um interpretador de cron. O custo é quanto os mesmos
tokens custariam a preço de API em dezembro de 2026. As assinaturas não divulgam como contam a cota, então é só
uma aproximação.

| Quem fez as 12 tarefas | Acertos | Custo por rodada | Tokens por rodada |
|---|:---:|---:|---:|
| **Neural** | 24 de 24 | US$ 0,53 | 1,40 mi |
| Neural antes desta mudança | 10 de 12 | US$ 4,63 | 1,50 mi |
| Só ChatGPT Sol | 20 de 20 | US$ 0,62 | 1,44 mi |
| Só Claude Sonnet | 12 de 12 | US$ 2,17 | 1,97 mi |
| Só Claude Opus | 12 de 12 | US$ 3,38 | 1,20 mi |
| Só Gemini Hydrogen | 9 de 12 | US$ 0,70 | 0,55 mi |
| Só ChatGPT Luna | 18 de 20 | US$ 0,03 | 1,23 mi |

- Contra o Opus sozinho, custou 84% menos, com 17% **mais** tokens. Contra o Sol sozinho, só 14% menos.
- Os modelos foram escolhidos a partir das 8 primeiras tarefas. As outras 4 eram inéditas, e o resultado se manteve.
- Cada tarefa rodou uma ou duas vezes, e nenhuma chegou ao Claude nem precisou escalar. Projetos grandes não foram medidos.

**5. Escalonamento com teto.** No máximo **4 tentativas** por tarefa. Um desenho anterior podia chegar a 8.

**6. Timeout que de fato mata.** No Windows, matar só o shim `.cmd` do npm deixava o `node` vivo, editando
arquivos e segurando o pipe. O código antigo travava **30 s**; agora mata a árvore de processos em **~2 s**.

---

## Por que existe

Você paga Google, ChatGPT Plus e Claude Pro. Na prática, usa um por vez: abre três terminais, cola a mesma
tarefa, e gasta o Opus para renomear uma variável porque era a aba que estava aberta.

O Neural é o colega que olha a tarefa, decide quem deve fazê-la e só chama o caro quando o barato não dá conta.

| Antes | Com o Neural |
|---|---|
| Você escolhe a IA no chute | O orquestrador dá uma nota de 1 a 9 com uma rubrica |
| Opus para listar arquivos | Luna para listar arquivos, Opus para o compilador |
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
    C -- "não" --> O["Orquestrador: ChatGPT Luna + rubrica.md"]
    O --> L
    L -->|"1-3"| A["ANJO · ChatGPT<br/>Luna · Terra · Sol"]
    L -->|"4-6"| R["ARCANJO · Gemini<br/>Hydrogen Low · Medium · High"]
    L -->|"7-9"| S["SERAFIM · Claude<br/>Haiku · Sonnet · Opus"]
    A -- "falhou, vazio ou ESCALAR:" --> R
    R -- "falhou, vazio ou ESCALAR:" --> S
    S -- "Haiku ou Sonnet falhou" --> X["Opus: última chance"]
    A & R & S & X --> OK["Resposta"]
```

**Classificação.** O orquestrador é um modelo muito barato (ChatGPT Luna). Ele lê [`rubrica.md`](rubrica.md)
e devolve `{"level": N}`. Roda fora do seu projeto, para não sair lendo arquivos à toa. Se não responder
nada aproveitável, a tarefa vai para o nível 5 e o escalonamento corrige se precisar.

**Os nove agentes.** Três tiers, três forças cada:

| Nível | Tier | IA | Agente | Modelo / ajuste |
|:---:|---|---|---|---|
| 1 | Anjo | ChatGPT | Luna | `gpt-6-luna`, esforço medium |
| 2 | Anjo | ChatGPT | Terra | `gpt-6.1-terra`, esforço low |
| 3 | Anjo | ChatGPT | Sol | `gpt-6.2-sol`, esforço medium |
| 4 | Arcanjo | Gemini | Hydrogen Low | `gemini-4-hydrogen-low` |
| 5 | Arcanjo | Gemini | Hydrogen Medium | `gemini-4-hydrogen-medium` |
| 6 | Arcanjo | Gemini | Hydrogen High | `gemini-4-hydrogen-high` |
| 7 | Serafim | Claude | Haiku | `--model haiku` |
| 8 | Serafim | Claude | Sonnet | `--model sonnet` |
| 9 | Serafim | Claude | Opus | `--model opus` |

**Escalonamento na mesma força.** Se o agente falha, devolve vazio ou responde `ESCALAR: <motivo>`, a tarefa
pula para a **próxima IA com a mesma força**: Terra → Hydrogen Medium → Sonnet (e Sol → Hydrogen High → Opus). No Claude, a última chance é o
Opus. A próxima IA recebe só o motivo da falha, não a saída inteira: não refaz o diagnóstico nem paga por ele.

**Falha de infraestrutura não é culpa da tarefa.** Cota esgotada, login faltando ou CLI ausente: o Neural pula
aquela IA sem repassar o erro como "motivo". Em caso de cota, a IA fica em pausa por `quota_cooldown_minutes`
(30 por padrão), e as próximas execuções nem tentam chamá-la.

**Idioma.** Os agentes respondem no idioma em que a tarefa foi escrita.

**O que vai no prompt de cada agente,** nesta ordem: as skills ligadas, o trecho relevante do mapa do projeto
(se houver graphify), a regra da equipe (`ESCALAR:`), a tarefa e, se for o caso, o motivo da falha anterior.

### Modelos de orquestração

O `strategy` define *como* a equipe trabalha numa tarefa. Escolha na linha de comando (`--strategy NOME`),
no seletor do chat ou em Configurações. Os modelos ficam em `strategies`:

| Modelo | O que faz |
|---|---|
| `hierarquia` (padrão) | O original: nota de 1 a 9, IA certa, sobe se falhar |
| `economia` | Começa sempre no Luna, sem triagem: não paga a classificação |
| `dupla` | O executor faz e o Claude Sonnet revisa, corrige e roda os testes |
| `ataque-defesa` | O construtor faz, o atacante (Sol) tenta quebrar, o defensor (Sonnet) corrige |
| `conselho` | Sol + Hydrogen Medium + Sonnet respondem em paralelo, sem editar; o Opus julga. É o mais caro |

Cada etapa recebe o resultado da anterior, e a execução para na primeira etapa que falhar. Para criar o seu,
use Configurações, Orquestração (o JSON é validado antes de salvar). Cada etapa tem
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
neural-cli "refatore utils.py" --strategy dupla
```

### Multitarefa

```bash
# três tarefas, cada uma classificada e roteada para a sua IA, ao mesmo tempo
neural-cli "documente utils.py" "crie testes para parser.py" "revise o README"

# uma tarefa grande: o orquestrador divide em subtarefas independentes e roda em paralelo
neural-cli --plan "adicione login, recuperação de senha e página de perfil"
```

Até `max_parallel` execuções rodam juntas (3 por padrão); o resto espera na fila. No `--plan`, o
orquestrador gera no máximo `plan_max_subtasks` partes. Cada uma edita a própria cópia do projeto, e o Neural
junta tudo no final. Um plano interrompido continua com `--resume ID` ou pelo botão Retomar.

### Skills

Arquivos `SKILL.md` injetados nas três IAs, para que todas sigam as mesmas regras.

- **`neural-core`** vem ligada: direto ao ponto, menor mudança completa, rodar os testes antes de dizer
  "terminei", fechar com uma linha sobre o que ficou de fora.
- **O hub** ([`skills/hub.json`](skills/hub.json)) traz uma curadoria: ponytail, regras e verification-loop do
  ECC, skills do mattpocock (TDD, diagnóstico de bugs, code review e outras), `impeccable` (pbakaus,
  Apache-2.0), `security-audit` (Cloudflare, MIT), `hallmark` (Nutlope, MIT) e `anatomy` (wheresryan22, MIT):
  19 entradas no total. **`security-audit`, `hallmark` e `anatomy` são grandes e custam muitos tokens por
  chamada**; a página avisa antes de você ligar.
- Em Configurações, Skills, você instala qualquer `SKILL.md` por URL do GitHub. Ela chega **desligada**, e a
  página mostra quantos tokens ela custa por chamada antes de você ligar.

### graphify (opcional)

Se o projeto tem uma pasta `graphify-out/`, o Neural consulta o grafo e injeta **só o trecho relevante** do
mapa do projeto (até `graphify_max_chars`). O agente explora menos e gasta menos. Sem graphify, nada muda.

```bash
uv tool install graphifyy
```

### O app

Abra o `neural.exe`. Ele mostra as conversas de cada projeto, a revisão das mudanças e o Cérebro 3D. A interface
respeita `prefers-reduced-motion`.

- **Conversas:** mande uma tarefa, continue com o mesmo agente, anexe arquivos, pare ou retome um plano.
- **Revisão:** veja o diff e os testes de cada execução, marque como revisada ou desfaça. Desfazer preserva edições posteriores.
- **Cérebro:** o caminho de cada tarefa pelos nove agentes, ao vivo ou pelo histórico.
- **Saldo dos planos:** quanto resta em cada assinatura e quando renova.
- **Terminal e MCP:** o que os agentes estão fazendo e quais servidores MCP podem usar em cada projeto.
- **Uso:** tokens gastos e economizados, taxa de sucesso e gasto por dia.
- **Idiomas:** Português, English e Español, com temas claro e escuro.

---

## Instalação

Requisitos: **Windows 10 ou 11 (x64)** e pelo menos uma das assinaturas. O app usa o WebView2, que vem com o
Windows 11 e com o Microsoft Edge no Windows 10. O Git é necessário para revisar, desfazer e rodar partes em
paralelo. Sem o Gemini, outra IA ou o nível 5 cobre a classificação, e o resto funciona.

### 1. Os três CLIs

```powershell
irm https://antigravity.google/cli/install.ps1 | iex   # Gemini (Antigravity CLI: agy)
npm install -g @openai/codex                           # ChatGPT (precisa de Node.js)
irm https://claude.ai/install.ps1 | iex                # Claude Code
```

### 2. Login com a assinatura, não com chave

| IA | Comando | Conta |
|---|---|---|
| Gemini | `agy` | sua conta Google |
| ChatGPT | `codex login` | "Sign in with ChatGPT" |
| Claude | `claude auth login` | Pro ou Max |

> O Gemini entra pelo Antigravity CLI porque o Gemini CLI não aceita mais contas individuais.

### 3. Baixar e abrir

Baixe o `Neural-native-0.4.0-x64.zip` na [versão mais recente](https://github.com/acpereiraz/Neural/releases/latest).
Extraia os três executáveis na mesma pasta e abra o `neural.exe`. Eles não são assinados, então o Windows pode avisar
na primeira execução.

Para conferir os CLIs no terminal, execute nessa pasta:

```powershell
.\neural-cli --doctor
```

O `--doctor` confere, IA por IA, se o CLI está instalado e logado.

**Compilar por conta própria.** Você precisa do [Rust](https://rustup.rs) 1.92 ou mais novo e do Visual Studio C++
Build Tools. O pacote fica em `dist/`:

```powershell
git clone https://github.com/acpereiraz/neural
cd neural
powershell -ExecutionPolicy Bypass -File native/package.ps1
```

### 4. Trazer o histórico da 0.3.1 (opcional)

Feche os dois apps e execute `.\neural-cli --import "$env:APPDATA\Neural"`. O perfil antigo é apenas lido.

---

## Feito em Rust

O núcleo, a linha de comando, o servidor local e a janela foram reescritos em Rust, em [`native/`](native/).

- A interface é a mesma. O app mostra o [`view.html`](view.html) pelo WebView2 do Windows, servido pelo núcleo em
  Rust em `127.0.0.1`.
- Foi testado com tarefas reais no Gemini e no Claude: classificação automática, planos em paralelo, parar e
  retomar, continuar, revisar e desfazer. O ChatGPT estava sem cota nesse teste, então só a troca para outra IA foi
  conferida.
- O roteamento dá as mesmas respostas da versão anterior em 31.104 cenários.

A versão anterior, em Python e Electron, não faz mais parte desta branch. O último código dela está na
[tag `v0.4.0`](https://github.com/acpereiraz/Neural/tree/v0.4.0). Veja em [docs/RUST-NATIVE.md](docs/RUST-NATIVE.md) o que foi testado e os limites conhecidos.

---

## Comandos

| Comando | O que faz |
|---|---|
| `neural-cli "tarefa"` | Classifica, roteia e resolve na pasta atual |
| `neural-cli "tarefa" --cwd C:\projeto` | Os agentes leem e editam arquivos nessa pasta |
| `neural-cli "tarefa" --level 7` | Pula a classificação (uma chamada a menos) |
| `neural-cli "t1" "t2" "t3"` | Várias tarefas em paralelo |
| `neural-cli --plan "tarefa grande"` | Divide em subtarefas independentes e roda em paralelo |
| `neural-cli "tarefa" --strategy dupla` | Escolhe o modelo de orquestração |
| `neural-cli --doctor` | Instalação e login dos 3 CLIs (o e-mail aparece mascarado) |
| `neural-cli --backup-to DEST` | Exporta o perfil local sem execuções pendentes para uma pasta nova |
| `neural-cli --restore BACKUP DEST` | Confere os arquivos exportados e restaura em uma pasta nova |
| `neural-cli --stats` | Tokens por IA, taxa de sucesso, níveis, economia, gasto por dia |
| `neural-cli --resume ID` | Continua um plano interrompido |
| `neural-cli "tarefa" --estimate` | Estima os tokens sem executar |
| `.\neural-cli --import PASTA` | Traz o histórico de um perfil anterior |
| `cargo test --locked` (em `native/`) | Testes com um CLI falso, sem gastar cota |

O código de saída é `0` quando resolve e `1` quando todas as tentativas falham.

---

## Recuperação do perfil e verificação

Feche o Neural antes de usar os comandos de backup. O app e o `neural-cli` usam o mesmo perfil, em `%APPDATA%\Neural Rust Preview`. Defina `NEURAL_HOME` ou use `--home` para outro. Escolha um destino fora do perfil. Proteja as exportações, pois contêm pedidos, anexos, preferências, configurações e snapshots do Git. A restauração confere os hashes SHA-256 e a integridade do SQLite. O perfil original e os arquivos do projeto permanecem intactos. Caminhos absolutos de conversas antigas continuam apontando para os locais originais.

Para resultados estruturados, configure `verify_cmd` com um comando como `pytest --junitxml="{junit}"`. O Neural substitui o marcador pelo caminho de um relatório temporário e compara os testes antes e depois de cada tentativa. Se um teste ativo desaparecer ou for ignorado, a verificação falha. Marcar uma revisão como revisada registra a decisão. As mudanças já estão na pasta.

`prompt_max_chars` limita o tamanho do pedido enviado ao agente executor. Zero desativa o limite. Quando falta espaço, o Neural omite primeiro o mapa opcional do projeto. Se as instruções obrigatórias ainda excederem o limite, pede a divisão da tarefa. A checagem do CLI verifica os argumentos anunciados. O provedor continua responsável por aplicar as permissões.

## Saldo dos planos

Clique em **Saldo dos planos**, acima de **Core local**. Cada barra mostra quanto resta na janela com menor saldo informado. Abra o painel para comparar grupos de modelos, janelas e horários locais de renovação. Amarelo indica até 30% disponíveis e vermelho até 10%. São alertas visuais do Neural. A pausa local após uma falha de cota tem duração independente.

Com a janela visível, o Neural consulta [Agy](https://antigravity.google/docs/cli/commands/usage/) e [Codex](https://developers.openai.com/codex/app-server/) a cada minuto. No Windows, o Neural abre um console privado e oculto do Claude Code ao exibir o painel pela primeira vez e a cada cinco minutos enquanto o app está visível. Executa o [comando local /usage](https://code.claude.com/docs/en/commands), fecha o painel e lê os dados da StatusLine. A consulta só confirma o comando quando reconhece a opção no menu em inglês. Se o CLI pedir login ou confirmação de pasta, a consulta para sem aceitar nada. O Neural continua lendo a última amostra válida. O traço indica dado indisponível. Os tokens conhecidos das últimas 24 horas incluem todos os projetos locais. A fração de verificadas conta tentativas com teste aprovado e execução concluída com sucesso. O saldo vem da conta e inclui uso externo.

**Distribuição automática.** O Neural compara as janelas aplicáveis de cada IA antes de distribuir o trabalho. A reserva desejada vai de 40% no começo da janela até 5% perto da renovação. Sem horário ou duração, usa 22,5%. Vale a menor margem entre saldo e reserva. Por exemplo, 15% com dez minutos restantes numa janela de cinco horas é confortável, mas 15% com seis dias restantes na semana pode desviar a tarefa. A reserva é uma preferência. Uma tarefa longa ainda pode esgotar a cota.

O roteamento mantém o nível de complexidade ou sobe na hierarquia, desconta carga simultânea e explica trocas na conversa. Um saldo confirmado de 0% exclui a IA da seleção automática. Sem alternativa elegível, a execução termina com aviso de cota. Leituras vencidas ou ausentes mantêm a ordem normal. Níveis explícitos e sessões retomadas não são redistribuídos pelo saldo. No terminal, o Claude depende da última leitura local da StatusLine.

**StatusLine opcional.** Para atualizar as janelas de 5 horas e 7 dias também durante suas sessões interativas, adapte o trecho abaixo no [statusLine do Claude Code](https://code.claude.com/docs/en/statusline), usando o caminho absoluto do `neural.exe`. Se já usa outra barra, preserve o comando existente e encaminhe uma cópia do JSON de entrada ao Neural.

```json
{
  "statusLine": {
    "type": "command",
    "command": "\"C:/Apps/Neural/neural.exe\" --statusline"
  }
}
```

O Neural grava apenas limites normalizados e horário em `~/.neural/claude-limits.json`. Os percentuais expiram após 15 minutos. Use a mesma conta no terminal e no Neural.

## Configuração

`config.json` traz os padrões e vai embutido nos executáveis. O que você muda em Configurações vai para o
`config.local.json` do perfil, e só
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

Quer outro critério de nota? Edite [`rubrica.md`](rubrica.md), que é texto puro, e compile de novo.

---

## Segurança

- **Sem cobrança por API.** Antes de chamar os CLIs, o Neural remove do ambiente as variáveis que fariam
  algum deles cobrar por API, Vertex ou proxy: `ANTHROPIC_*`, `OPENAI_*`, `GEMINI_API_KEY`, `GOOGLE_API_KEY`,
  `GOOGLE_CLOUD_*` e afins.
- **Servidor só local.** A página do app fala com o núcleo em Rust em `127.0.0.1`. Todo `POST` exige um token por
  sessão embutido na página e um `Host` local: outro site aberto no seu navegador não consegue mandar tarefas.
- **Só pastas que você escolheu.** O app aceita tarefas apenas em projetos escolhidos no seletor de pastas do Windows.
- **Skills só do GitHub.** A instalação aceita apenas `github.com/.../blob/...` ou `raw.githubusercontent.com`,
  com nome validado e limite de tamanho.
- **Seu texto fica em casa.** `neural.db` contém o texto das tarefas e está no `.gitignore`. Não publique.

Permissões dos agentes: o modo padrão aceita edições de arquivos sem pedir confirmação, o Codex roda comandos
dentro do sandbox `workspace-write`, e o Claude só pode rodar comandos de teste (`pytest`, `unittest`, `npm test`,
`cargo test`, `go test`, `dotnet test`). Esses testes executam o código do seu projeto **sem sandbox**. O Gemini não
roda comandos. Você pode escolher outro modo em Configurações ou com `--permission`. Use `--cwd` num repositório git limpo, para revisar e desfazer o que mudarem.

---

## Limites honestos

- **A classificação não é de graça.** Sem cache e sem `--level`, cada tarefa paga ~10,4 mil tokens a mais.
  Para uma tarefa trivial e única, ir direto num CLI sai mais barato.
- **Escalar custa.** Cada degrau é uma chamada nova, com o pedágio fixo da tabela lá em cima.
- **A nota é a opinião de um modelo.** O Luna pode errar o nível. O escalonamento conserta para cima;
  para baixo, ninguém conserta, e você paga um Claude onde bastava um Gemini.
- **`--plan` depende de uma boa divisão.** Cada parte trabalha na própria cópia e o Neural junta as mudanças. Um
  agente resolve os conflitos, mas, se o orquestrador dividir mal, duas partes ainda podem precisar uma da outra.
- **Nomes de modelo e flags de CLI mudam.** Quando mudarem, o conserto é em Configurações ou no `config.json`, não no código.
- **No Windows, o prompt do `agy` vai como argumento**, limitado a ~32 mil caracteres.
- **Só Windows por enquanto.** O app nativo foi testado no Windows 10. Não é assinado nem tem instalador.
- **Os termos de uso de cada plano continuam valendo.** O Neural só chama os CLIs oficiais; ele não amplia
  a cota de ninguém.

---

## FAQ

**`agy` não encontrado logo após instalar?**
Abra um terminal novo: o PATH só é atualizado em sessões novas. Confira com `neural-cli --doctor`.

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
Não. Os testes que chamam uma IA usam o [`fake_cli.rs`](native/examples/fake_cli.rs), um CLI falso que finge ser cada
IA, inclusive quando ela trava ou estoura a cota.

**Posso trocar os modelos?**
Sim, em Configurações, Agentes e modelos. Só não chame o Haiku de Opus; o app não vai perceber,
mas a sua fatura de cota vai.

**Por que não usar as APIs, que são mais simples?**
Porque API cobra por token, e você já paga uma mensalidade. O Neural existe para usar o que já está pago.

---

## Anatomia

```
native/src/        núcleo, neural-cli, servidor local e janela, em Rust
native/tests/      testes, com um CLI falso em native/examples/
view.html          a interface: conversas, revisão, configurações e o cérebro 3D
vendor/            fontes e three.js, embutidos no executável
rubrica.md         critério de nota 1-9 do orquestrador
config.json        CLIs, 9 agentes, modelos de orquestração, timeouts e padrões
skills/            neural-core + hub.json com a curadoria
```

Cada passo vira uma linha na tabela `events` do `neural.db` (`task` → `classified` → `dispatch` → `result` … → `run_end`), que
alimenta o app e o `--stats`.

## Licença

[MIT](LICENSE).
