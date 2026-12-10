# Neural

Gemini, ChatGPT e Claude trabalhando como **uma equipe só**, usando os planos pagos que você já tem.
**Nenhuma chave de API, nenhum crédito extra**: o Neural chama os CLIs oficiais de cada IA, logados na sua conta.

```
tarefa ─► Gemini (orquestrador) classifica 1..9
            │
            ├─ 1-3  ANJO     → Gemini   (Hydrogen · Carbon · Neon)
            ├─ 4-6  ARCANJO  → ChatGPT  (esforço low · medium · high)
            └─ 7-9  SERAFIM  → Claude   (Haiku · Sonnet · Opus)
```

**Escalonamento:** se o agente falhar, devolver vazio ou responder `ESCALAR:`, a tarefa pula para a
**próxima IA com a mesma força** (Carbon → GPT-Medium → Sonnet). No Claude, a última chance é o Opus.
A próxima IA recebe só o motivo da falha, não a saída inteira.

**Cota esgotada ou login faltando** não é culpa da tarefa: o Neural pula aquela IA sem repassar o erro e,
se for o Claude, não gasta o Opus tentando de novo.

**Economia de tokens:** cada chamada de CLI já custa milhares de tokens só de prompt de sistema
(um "pong" no Codex gasta ~6,5 mil). Por isso o Neural minimiza *chamadas*: classifica com o modelo mais
barato, fora do seu projeto, desliga extensões do Gemini (`-e none`) e MCPs do Claude (`--strict-mcp-config`),
e a rubrica só sobe de IA quando a inferior provavelmente falharia.

## Requisitos

- Python 3.10+ (só biblioteca padrão)
- Node.js 20+ (para o Gemini CLI)
- Pelo menos uma assinatura: Google AI Pro/Ultra, ChatGPT Plus/Pro, Claude Pro/Max.
  Sem o Gemini instalado, a classificação cai no nível 5 e o resto funciona.

## Instalação

```powershell
npm install -g @google/gemini-cli @openai/codex
```

Claude Code: <https://code.claude.com/docs/en/setup>

Faça login **com a assinatura** (não com chave de API) em cada um, e confirme:

| IA | Login | Conferir |
|---|---|---|
| Gemini | `gemini` → "Login with Google" | `echo oi \| gemini -p " "` responde |
| ChatGPT | `codex login` → "Sign in with ChatGPT" | `codex login status` → "Logged in using ChatGPT" |
| Claude | `claude auth login` → conta Pro/Max | `claude auth status` → `subscriptionType` preenchido |

Os três comandos (`gemini`, `codex`, `claude`) precisam estar no PATH. O Neural remove do ambiente dos
agentes as variáveis de chave de API, Vertex e proxy (`ANTHROPIC_*`, `OPENAI_*`, `GEMINI_API_KEY`...),
para nunca cair em cobrança por API.

## Uso

```powershell
git clone https://github.com/<voce>/neural
cd neural
python neural.py "Crie um script que renomeia fotos pela data EXIF" --cwd C:\meu\projeto
```

- `--cwd`: pasta onde os agentes vão **ler e editar arquivos** (padrão: a pasta atual).
  Use um projeto com git limpo, para revisar e desfazer o que eles mudarem.
- `--level N`: pula a classificação e manda direto para o nível N (1-9), economizando uma chamada.

## Eventos (base da live view 3D)

Cada passo vira uma linha em `events.jsonl`, com `run` (id da execução) e `ts`:
`task` → `classify_start` → `classified` → (`dispatch` → `result`)… → `run_end`.
`result.status` é `ok | escalate | error | timeout | quota | auth | missing`.
O arquivo contém o texto das tarefas: não o publique.

## Personalizar

- `config.json`: CLI, modelo e flags de cada um dos 9 agentes, e os timeouts.
  Permissões padrão: Gemini `auto_edit` e Claude `acceptEdits` editam arquivos mas não rodam shell;
  Codex roda shell dentro do sandbox `workspace-write`.
- `rubrica.md`: o critério que o orquestrador usa para dar a nota de 1 a 9.

## Testes

```powershell
python -m unittest discover -s tests
```

Usam um CLI falso (`tests/fake_cli.py`): não gastam nada da sua cota.

## Licença

MIT
