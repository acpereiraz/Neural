# Neural

Gemini, ChatGPT e Claude trabalhando como **uma equipe só**, usando os planos pagos que você já tem.
**Nenhuma chave de API, nenhum crédito extra**: o Neural chama os CLIs oficiais de cada IA, logados na sua conta.

```
tarefa ─► Gemini (orquestrador) classifica 1..9
            │
            ├─ 1-3  ANJO     → Gemini   (Hydrogen · Carbon · Neon)
            ├─ 4-6  ARCANJO  → ChatGPT  (esforço low · medium · high)
            └─ 7-9  SERAFIM  → Claude   (Haiku · Sonnet · Opus)

se o agente falhar ou responder "ESCALAR:", a tarefa pula para o
primeiro agente da próxima IA (ex.: Neon → GPT-Low → Haiku), levando só o motivo da falha
```

**Economia:** no máximo 3 tentativas por tarefa (uma por IA). A classificação usa o modelo mais barato do Gemini e roda fora do seu projeto, então não lê arquivos. A rubrica manda subir de IA só quando a inferior provavelmente falharia.

## Requisitos

- Python 3.10+ (só biblioteca padrão)
- Node.js 20+ (para os CLIs do Gemini e do Codex)
- Pelo menos uma assinatura: Google AI Pro/Ultra (ou conta Google grátis), ChatGPT Plus/Pro, Claude Pro/Max

## Instalação

```powershell
npm install -g @google/gemini-cli @openai/codex
```

Claude Code: <https://docs.claude.com/en/docs/claude-code/setup>

Depois faça login **com a assinatura** (não com chave de API) em cada um:

| IA | Comando | Escolha |
|---|---|---|
| Gemini | `gemini` | "Login with Google" |
| ChatGPT | `codex login` | "Sign in with ChatGPT" |
| Claude | `claude auth login` | sua conta Pro/Max |

Confira: `claude auth status` deve mostrar `subscriptionType` preenchido.
O Neural remove `*_API_KEY` do ambiente dos agentes para nunca cair em cobrança por API.

## Uso

```powershell
git clone https://github.com/<voce>/neural
cd neural
python neural.py "Crie um script que renomeia fotos pela data EXIF" --cwd C:\meu\projeto
```

- `--cwd`: pasta do projeto onde os agentes vão ler e editar arquivos
- `--level N`: pula a classificação e manda direto para o nível N (1-9)

Cada passo vira uma linha em `events.jsonl` (`task`, `classified`, `dispatch`, `result`), que é a base para a futura visualização 3D em tempo real.

## Personalizar

- `config.json`: qual CLI, modelo e flags cada um dos 9 agentes usa. As flags de permissão
  (`auto_edit`, `--full-auto`, `acceptEdits`) deixam os agentes **editar arquivos** em `--cwd`; troque se quiser algo mais restrito.
- `rubrica.md`: o critério que o orquestrador usa para dar a nota de 1 a 9.

## Testes

```powershell
python test_neural.py
```

## Licença

MIT
