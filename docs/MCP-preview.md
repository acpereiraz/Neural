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

## Descoberta por projeto

Abra **Terminal & MCP** com a pasta vinculada. Em **Detectados**, use **Vincular**, escolha as IAs e confirme em **Salvar**. O teste só é iniciado pelo botão **Testar**. Para desvincular, exclua o registro do projeto. A configuração de origem permanece intacta.

O Neural consulta os arquivos JSON do Claude Code e do Agy, além do TOML do Codex com Python 3.11 ou superior. A pesquisa inclui configurações do usuário e da pasta selecionada. Nomes idênticos em fontes distintas têm referências separadas. O vínculo guarda uma referência, uma impressão digital e as escolhas do projeto. Se a origem mudar ou desaparecer, o Neural suspende o vínculo até nova revisão. Os valores das variáveis de ambiente importadas são resolvidos no núcleo. O relay de stdio usa um arquivo temporário privado durante a execução.

Os manifestos de plugins são exibidos como inventário. Um plugin em cache pode estar desativado. Servidores com autenticação especial, cabeçalhos, restrições de ferramentas ou dependência de um host exigem configuração manual. A seleção controla as conexões adicionadas pelo Neural. Os servidores carregados independentemente pelas CLIs seguem as permissões dessas CLIs.

**Figma Desktop** preenche o endereço local http://127.0.0.1:3845/mcp. Salve e teste com o servidor do Figma habilitado. O botão não ativa uma assinatura. O exemplo em [examples/figma-neural](../examples/figma-neural/manifest.json) é um plugin de desenvolvimento independente para gerar uma nova prancheta editável no Figma Design. Ele funciona sem conexão MCP e sem acesso à rede.
