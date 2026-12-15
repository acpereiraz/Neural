# Neural MCP Preview

A branch `feature/mcp-terminal` implementa a primeira versão de K-05. O aplicativo usa um perfil próprio em `%APPDATA%\Neural MCP Preview`. As assinaturas e as CLIs instaladas continuam sendo as do computador. Para reproduzir a distribuição, execute na raiz do repositório com as dependências instaladas

```powershell
.\node_modules\.bin\electron-builder.cmd --win zip --config.directories.output=dist/mcp-preview --config.appId=dev.neural.mcp.preview '--config.productName=Neural MCP Preview'
```

## Teste local

1. Abra uma pasta de teste em **Neural MCP Preview**. Evite executar tarefas simultâneas na mesma pasta pelo Neural estável.
2. Abra **Terminal & MCP**, clique em **+ Demo** e depois em **Testar**. O servidor responde ao protocolo e lista `neural_ping`. Esse teste dispensa chamadas aos modelos.
3. Clique em **Editar**, marque Agy, Codex e Claude e salve. A lista de aprovação automática da demo contém apenas `neural_ping`.
4. Em uma conversa nova, use o modo de edição e peça “Use apenas a ferramenta MCP neural_ping e devolva o resultado literal”. Para testar separadamente, selecione um nível de cada provedor. Espere `NEURAL_PONG`. Cada tarefa real consome saldo da assinatura correspondente.
5. Abra **Terminal & MCP** durante a tarefa. A seção da direita mostra as últimas ações reportadas por projeto e IA. A seção da esquerda mostra a hora e o resultado do último teste, as sessões com o servidor configurado e o indicador ● MCP quando um processo stdio respondeu à inicialização. O teste encerra sua conexão. As sessões abrem suas próprias conexões.
6. Desmarque as IAs ou exclua a entrada para impedir novas ativações. Sessões já abertas conservam as opções que receberam ao iniciar.

## Cadastro e permissões

O cadastro de cada pasta fica em `mcp-projects.json` no perfil. Use um executável confiável com os argumentos em um vetor JSON de strings para stdio. Para Streamable HTTP, forneça uma URL HTTPS ou HTTP local. O teste faz initialize, notifications/initialized e tools/list. O painel exibe a primeira página, limitada a 200 ferramentas. OAuth e cabeçalhos privados não têm configuração nesta prévia. Os argumentos são salvos em texto simples. Evite incluir credenciais.

O botão **Testar** executa o programa indicado mesmo quando nenhuma IA está marcada. Ao marcar um provedor, o Neural oferece o servidor nas próximas tarefas desse projeto. A lista de ferramentas controla a aprovação automática adicional. Os demais pedidos seguem as regras da CLI e podem ser recusados em execução sem interface. Não há injeção de servidores gerenciados na classificação, na divisão inicial ou no modo de planejamento. Configurações externas das CLIs continuam sob controle delas.

O Claude recebe --mcp-config e --allowedTools, o Codex recebe parâmetros de configuração por execução e o Agy recebe uma configuração temporária em `.agents/mcp_config.json` e permissões da sessão. Para o Agy, o Neural preserva as entradas existentes e rejeita colisões de nome. Restaura o conteúdo ao final se o arquivo não tiver sido alterado por terceiros. Após encerramento forçado, verifique se ficou uma entrada temporária com prefixo neural_. O nome de cada servidor gerenciado recebe esse prefixo.

O terminal é um visor de eventos com até 500 ações recentes no total. Só mostra o que a CLI reporta no fluxo da execução. Não é um shell interativo nem um inventário dos servidores externos. Os comandos podem conter informações privadas e ficam no histórico local. Há mascaramento básico de alguns padrões de segredo.
