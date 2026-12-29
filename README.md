<p align="center">
  <img src="brand/logo/final/maestro-horizontal.svg" alt="Maestro" width="340">
</p>

<p align="center">
  <b>Uma IDE pessoal em Rust onde o Claude Code trabalha e você rege.</b><br>
  Terminal no centro, várias features em paralelo, revisão do que o Claude fez e MRs do GitLab sem sair da janela.
</p>

<p align="center">
  <a href="https://github.com/rafaelmaestro/maestro/actions/workflows/ci.yml"><img src="https://github.com/rafaelmaestro/maestro/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/Rust-GPUI-orange" alt="Rust + GPUI">
  <img src="https://img.shields.io/badge/Linux-x86__64-blue" alt="Linux">
</p>

<p align="center">
  <img src="docs/media/hero.png" alt="Tela principal do Maestro" width="100%">
</p>

## Por que

O dia a dia é o Claude Code no terminal. O Maestro serve para **revisar depois** o que ele fez, e editar à mão é no editor que você já usa. Foi desenhado a partir disso:

- **O terminal é o centro.** É um terminal de verdade, rodando o [herdr](https://github.com/herdrdev/herdr) com o visual do seu Ghostty: zsh, vim, lazygit e qualquer TUI.
- **Várias features ao mesmo tempo, sem gerenciar worktree na mão.** Cada feature vira uma worktree com o próprio Claude, a própria porta e o próprio `docker compose`.
- **Você revisa antes de aceitar.** O diff da feature num buffer só, editável, com aceitar ou desfazer por bloco e checkpoint por turno do Claude.
- **Nada sai da máquina sem você ver.** Comentários, aprovações e merges passam por rascunho e confirmação.

## Funcionalidades

### Features em paralelo, terminal primeiro

<img src="docs/media/features.gif" alt="Criando uma feature e acompanhando o Claude" width="100%">

- **Nova feature (`Alt+N`):** branch, base e prompt. O Maestro cria a worktree, copia os `.env*`, roda o setup do repo e abre o `claude` já com a tarefa.
- **Lateral:** mostra o estado de cada agente (*precisa de você*, *trabalhando*, *pronto pra revisar*, *parado*), com custo e contexto usado.
- **Mascote e fila de atenção (`Ctrl+Shift+Espaço`):** levam você direto ao pane que pediu permissão.
- **`Ctrl+Shift+1…9`** pula de feature. **`Ctrl+Shift+←/→`** troca de pane e, na borda direita, entra no painel de revisão.
- **Melhor de N:** 2 ou 3 tentativas do mesmo prompt, com modelos diferentes, e uma tela para comparar.

### Revisão do que o Claude fez

<img src="docs/media/review.gif" alt="Revisão em multibuffer" width="100%">

- Todas as mudanças da feature num buffer só. Dá para editar ali mesmo, e a edição vai para o arquivo.
- **Aceitar** ou **Desfazer** por bloco, com `Ctrl+Z`.
- **Turnos:** cada mensagem enviada ao Claude grava um checkpoint. Você filtra a revisão por turno e pode voltar para antes de qualquer um.
- **Comentar e enviar:** comentários viram um prompt único com **Enviar ao Claude**, e as suas edições vão junto.
- **Testes afetados:** rodam num split do terminal.

### Abrir no seu editor

O Maestro não tem editor próprio: ele abre o que você já usa.

- **Abrir em ▾ (`Ctrl+Shift+O`):** abre a worktree da feature em foco no seu editor. A seta lista os editores achados no `PATH` (VS Code, Cursor, Zed, VSCodium, IntelliJ, WebStorm, GoLand, PyCharm, RustRover) e o gerenciador de arquivos; o escolhido fica salvo em `~/.config/maestro/editor.json`.
- **Na linha certa, na janela certa:** `↗ Editor` num bloco do diff, **Abrir no editor** no arquivo, o `↗` da lateral e o clique em **Problemas** abrem `arquivo:linha` dentro da janela daquela worktree.
- **Mudanças** na lateral: nome do arquivo primeiro, pasta nova numa linha só.

### MRs do GitLab

<img src="docs/media/mrs.gif" alt="Revisão de MR lado a lado" width="100%">

- **Inbox:** *Para revisar*, *Revisados*, *Meus* e o seu grupo, com o estado do CI e um aviso de commits novos desde a sua última revisão.
- **Ritmo de MRs:** em *Meus*, uma faixa mostra quantos MRs você abriu na semana contra a meta (15, ou `MAESTRO_MR_GOAL`), hoje, na semana passada, no mês e em média, com uma barra para cada uma das últimas 8 semanas e a atual. Conta todo MR que você criou, inclusive os fechados sem merge.
- **Diff:** lado a lado por padrão (`S` alterna para unificado), arquivos colapsáveis e **Ocultar gerados** (lockfiles, snapshots, minificados).
- **Comentários:** rascunho numa linha (`C`), **Responder** em threads e **Resolver**. Tudo sai como **uma review só** no **Publicar** (`Ctrl+⏎`).
- **Aprovar** e **Merge** com squash e opção de apagar a branch. O botão fica apagado, com o motivo, quando o GitLab não permite.
- **Revisor Claude (`⇧R`):** os achados viram rascunhos que você edita ou descarta antes de publicar.
- **Notificações:** MR novo para revisar ou resposta numa thread sua aparecem dentro do app e, com a janela fora de foco, no sistema.
- **Vigia dos seus MRs:** todo MR seu de uma feature do Maestro (aberto pelo botão, pelo `/mr` ou por `glab mr create`, incluindo as fatias `<branch>-n`) é vigiado sozinho. MR fora de feature vai ao Claude solto cuja sessão rodou o `glab mr create` dele (achado no transcript em `~/.claude/projects`), desde que ele seja o único Claude naquele diretório. Pipe que falha, thread nova e o revisor Claude, que roda uma vez depois do verde, vão ao Claude da feature, que delega a um agente em background por MR (`mr-<repo>-<iid>`). Esse agente corrige, faz push e responde na thread. Com o pipe verde, o Maestro tira o MR do draft: os bots de IA de revisão só comentam e o time só é avisado com o MR fora do draft. Depois de 3 falhas seguidas do mesmo job, o vigia para e avisa. O Claude não recebe nada enquanto espera você responder uma pergunta ou permissão. Para o agente não parar em pedido de permissão, libere `Bash(git push:*)` e `Bash(glab api:*)` no `~/.claude/settings.json`.

### Nitzsche, o revisor automático

- **Um agente por MR:** com a revisão automática ligada, o Nitzsche cuida de cada MR em que você é reviewer e dos do seu grupo, no modo Agentes, ao lado do Mergeável. Cada revisão roda o revisor Claude por dimensão (correção, segurança, contrato e dados, descrição × diff, injeção no texto do MR), só com ferramentas de leitura, os outros repos locais e a base de conhecimento.
- **Para revisar:** cada linha mostra o retrato e o veredito (na fila, revisando, comentou, aprovou, revise você). O clique abre o detalhe no modo Agentes, com Diff, Contexto, Comentários e Aprovação. **Revisar agora** roda já, mesmo em draft, com o CI vermelho ou com o Nitzsche pausado; **Pular** segura o MR até o próximo commit; **Pausar** segura o agente daquele MR; **Ver relatório** abre na gaveta os checks, as afirmações conferidas e os achados da última revisão.
- **Modo Agentes:** uma linha no topo diz se algo precisa de você. Abaixo, *Seus MRs* (Mergeável) e *MRs dos outros* (Nitzsche) em lista compacta; pulados, aprovados e os que você revisou ficam recolhidos em *Sem nada a fazer*.
- **Pausar o Nitzsche:** o cabeçalho de *MRs dos outros* mostra quantos ele está revisando e o gasto do dia. Pausado, nenhum MR é revisado nem aprovado sozinho, e cada um guarda a memória: ao retomar, ele não revisa de novo o que já revisou.
- **Revise você:** quando o gate segura a aprovação, o MR vai para *Precisa de você* com o motivo, e sai quando você revisa ou pula. *Pediu mudanças*, *pedi para resolverem as threads* e *tirei minha aprovação* também avisam.
- **Comentários:** só o que o autor precisa resolver vira comentário, deduplicado contra o que o time já comentou. A descrição nunca vira comentário. Enquanto revisa, o MR ganha um 👀.
- **Quem aprova é o Maestro, não o modelo:** o veredito só propõe. A aprovação sai quando todos os checks passam, não há achado grave nem thread aberta, toda afirmação crítica foi confirmada, o pipeline está verde, o MR está fora do draft e sem commit novo, e você segue o autor. Commit novo que não passa de novo tira a aprovação.
- **Re-revisão:** depois de aprovar ou pedir mudanças, a próxima revisão olha só o delta.
- **Banco de produção só leitura:** quando o MR afirma algo sobre os dados, o revisor confere pelas conexões do `dbx` marcadas como só leitura, com um hook que barra qualquer SQL que não seja leitura. Sem acesso ao banco, a afirmação crítica segura a aprovação e o motivo aparece no detalhe.
- **Configuração** em `~/.config/maestro/ai-review.json`: `enabled` (o Pausar o Nitzsche), `auto_comment`, `never_approve` (prefixos de repo que nunca aprovam sozinhos), `read_only_connections`, `author_only_in` (autor → prefixos de path fora dos quais o MR dele não ganha Nitzsche), `author_instructions` (autor → texto extra para o prompt da revisão dos MRs dele; num `prompt.md` próprio, entra no marcador `{{criteria}}`) e `skip_repos` (repos ou grupos que o Nitzsche não revisa). O gasto conta no teto do dia dos agentes.

### Bancos (túneis)

- **Alt+3** lista os túneis que já são aliases no seu zsh (`cloud-sql-proxy` e `kubectl port-forward`). O zsh continua sendo a fonte: o Maestro só lê, liga e desliga.
- Cada túnel mostra a porta, o ambiente (dev, func ou prd, pelo nome) e se está de pé. **Enter** liga ou desliga, `/` filtra, e o clique na porta copia `localhost:<porta>`.
- **`Ctrl+Shift+D`** liga ou desliga um banco de qualquer tela. **Banco: ligar todos** e **desligar todos** estão na paleta.
- Ao abrir o Maestro, todos sobem sozinhos. Se a credencial do gcloud vencer e derrubar tudo, aparece um aviso só.

### Perguntar ao Claude e comando por descrição

<img src="docs/media/ask.png" alt="Perguntar ao Claude sobre um trecho e Ctrl+Shift+K" width="100%">

- **Perguntar ao Claude:** `?` num bloco do diff abre uma conversa sobre aquele trecho ("Explica este bloco", "Isso quebra quem chama?"). É só leitura: nada vira comentário sozinho.
- **Comando por descrição (`Ctrl+Shift+K`):** no terminal, você descreve o que quer e o comando é digitado no prompt **sem executar**.

### Tarefas e Problemas

<img src="docs/media/tasks.png" alt="Rodando uma tarefa e indo para o erro" width="100%">

- **▶ Rodar tarefa…:** encontra os scripts do `package.json`, os alvos do `Makefile`, `cargo` e `go`.
- Roda num split, e os erros caem na aba **Problemas**. O clique abre o arquivo na linha no seu editor.

### MRs empilhados e repos extras

<img src="docs/media/stack.png" alt="Feature empilhada e rebase" width="100%">

- **Em cima de:** uma feature parte da branch de outra, e o MR aponta para ela.
- **Rebase e mudança de base:** quando a mãe recebe commits, aparece **base mudou · Rebase**. Quando ela é mergeada, **Mover para main**.
- **Feature: Adicionar repo…** (paleta): quando você descobre que precisa mexer em outro repo, a mesma branch vira uma worktree lá e o Claude passa a enxergar a pasta.

### Vault

<img src="docs/media/vault.png" alt="Vault com notas e grafo" width="100%">

- A sua memória de trabalho em Markdown, com links `[[assim]]`, backlinks e grafo.
- Cada feature nova recebe a nota do repo no contexto do Claude.
- **Escritas automáticas:** só no Histórico de MR e na daily, sempre registradas e com desfazer.

### Auditoria de código

<img src="docs/media/audit.png" alt="Relatório de auditoria" width="100%">

- **Disparo e escopo:** nunca roda sozinha. É incremental desde a última auditoria, ou completa, sempre com estimativa e teto de custo.
- **Achados:** verificação adversarial de cada um e deduplicação contra os work items abertos e fechados. Também procura chamadas e consumos de eventos repetidos.
- **Depois do relatório:** o achado vira work item com confirmação, ou é marcado como "não é problema" para não voltar. "Corrigir em feature" cria a branch com o Claude.

### News

<img src="docs/media/news.png" alt="News filtrado pelo seu stack" width="100%">

- Notícias do [daily.dev](https://daily.dev), filtradas pelo que os seus repos usam (dependências, versão, imagem base) e pelo seu vault.
- Cada item diz **por que** apareceu e **o que pode afetar**.
- **Resumo do dia** na primeira abertura de cada dia.

### Celular (acesso remoto)

- **Celular: ligar acesso remoto** (paleta) sobe um servidor só em `127.0.0.1` e um túnel HTTPS do [ngrok](https://ngrok.com) até ele, e mostra um QR. A câmera do celular abre o painel no navegador, sem app.
- Na primeira leitura, o ngrok gratuito pode mostrar uma página de aviso: toque em **Visit Site** e leia o QR de novo (o aviso não gasta o token).
- No celular: as features com a fila de quem **precisa de você** no topo e, em cada uma, a conversa com o Claude lida do transcript da sessão (não do terminal): suas mensagens, as respostas com listas e tabelas, as ferramentas recolhidas em "▸ N ações" e um cartão com o que ele pede e um botão por opção do menu. **Terminal** mostra a tela crua com as teclas, para o que a conversa não cobre.
- Fica de fora de propósito: terminal livre, revisão, MRs e Nova feature.
- **📱 remoto** na barra de status mostra quanto falta para desligar. O clique reabre o QR, **Parear de novo** derruba o celular anterior e **Desligar** fecha o túnel.
- **Segurança:**
  - O acesso começa desligado a cada abertura do Maestro.
  - O QR pareia um aparelho só: o token vai no `#` da URL e vale uma vez. Depois o celular fica com um cookie `HttpOnly`.
  - O acesso desliga sozinho depois de 2 h sem uso ou 8 h ligado. Fechar o Maestro também derruba o túnel.
  - Quem tem a sessão manda prompts aos seus Claudes, e prompt vira comando na sua máquina.
  - O ngrok termina o HTTPS nos servidores dele e vê o tráfego (prompts e saída do terminal).
  - Numa máquina da empresa, confira a política de segurança antes de ligar.

### PRCs

<img src="docs/media/prcs.png" alt="Board de PRCs com as colunas do Jira" width="100%">

- O board de chamados de cliente do Jira em colunas, lido ao entrar na tela e pelo **Atualizar**, sem polling.
- **Arrastar** um card para outra coluna muda o status no Jira, com **Desfazer**; soltar na coluna de conclusão fecha o chamado.
- O card mostra a ACR (análise de causa raiz) ligada e marca **◆ receita** quando a base de conhecimento do vault (`prcs/<label>.md`) já tem uma nota para aquele tipo de chamado.
- **Análise (IA)**: arrastar o card para a coluna (ou `a`) abre o Claude numa aba do herdr, que lê o chamado, a receita e os seus repos e devolve de uma vez o diagnóstico, a **contingência sem código** e a solução definitiva (**ACR** com repo e arquivo). O resultado aparece no card.
- **Executar contingência** (`e`) roda os passos na mesma sessão, cada comando só com a sua aprovação: a sessão não carrega as suas regras `allow` e não edita os repos. **Criar ACR** (`c`) monta o card da ACR pela receita do vault.
- **Nova feature a partir da ACR:** com a ACR ligada, o diálogo de Nova feature abre já preenchido no repo apontado por ela.
- Clicar no card (ou Enter) abre o detalhe com o diagnóstico e os passos. "Ir para a sessão" leva à aba da análise, onde se aprova e conversa com o Claude; se a aba foi fechada, ela reabre a conversa.

## Instalação

**Pré-requisitos**
- Linux x86_64 com **Vulkan** funcionando (`vulkaninfo --summary`);
- [Ghostty](https://ghostty.org), cuja config o Maestro lê para fonte e cores;
- [herdr](https://github.com/herdrdev/herdr);
- [Claude Code](https://docs.claude.com/claude-code);
- [`glab`](https://gitlab.com/gitlab-org/cli) autenticado (`glab auth login`).

```sh
git clone git@github.com:rafaelmaestro/maestro.git && cd maestro
./scripts/deps.sh          # pacotes do GPUI, rustup e checagem do Vulkan
cargo build --release
./scripts/desktop.sh       # ícone e atalho no menu/dock
```

**Celular (opcional):** instale o [ngrok](https://ngrok.com/download) e configure o authtoken da sua conta:

```sh
ngrok config add-authtoken 'SEU_TOKEN'
ngrok config check
```

**News (opcional):** gere um token pessoal em [daily.dev/settings/api](https://daily.dev/settings/api) e salve:

```sh
mkdir -p ~/.config/maestro
install -m 600 /dev/stdin ~/.config/maestro/dailydev.token <<< 'SEU_TOKEN'
```

## Configuração

Por repositório, um `.maestro.toml` opcional define o setup da worktree:

```toml
setup = "npm ci"
```

Para a tela PRCs, `~/.config/maestro/prc.json` (fora do repo) diz qual board ler:

```json
{ "board": 123, "repos": "~/repos", "acr_link": "Problem/Incident" }
```

`acr_link` é o tipo de vínculo que liga o chamado à ACR no Jira; sem ele, vale qualquer vínculo com outro projeto.

Variáveis de ambiente:

| Variável | Para que serve |
|---|---|
| `MAESTRO_REPOS` | pasta onde ficam os seus repositórios (inbox de MRs, News, repos extras) |
| `MAESTRO_MR_GROUP` | grupo do GitLab cuja aba aparece na inbox de MRs |
| `MAESTRO_MR_GOAL` | meta de MRs abertos por semana (padrão 15) |
| `MAESTRO_VAULT` | pasta do vault (padrão `~/vault`) |
| `MAESTRO_HERDR_SESSION` | sessão do herdr usada pelo terminal |
| `MAESTRO_PRC` | caminho do `prc.json` |
| `MAESTRO_ASK_MODEL` | modelo do "Perguntar ao Claude" |
| `MAESTRO_AI_CONFIG` | config do revisor automático |
| `MAESTRO_STATE` | arquivo de estado (tutoriais, Resumo do dia) |
| `MAESTRO_FEATURES`, `MAESTRO_SEEN`, `MAESTRO_MR_NOTIFY`, `MAESTRO_MR_WATCH` | inventário das features, shas revisados, estado das notificações e do vigia de MRs |
| `MAESTRO_NEWS_TOKEN`, `MAESTRO_NEWS_CACHE`, `MAESTRO_NEWS_IGNORE`, `MAESTRO_CURL` | token, cache e ocultos do News, e o `curl` usado por ele |

As variáveis de caminho servem principalmente para rodar uma instância de teste isolada da sua.

## Atalhos

| Atalho | Ação |
|---|---|
| `Ctrl+Shift+P` | paleta de comandos |
| `Ctrl+Shift+O` | abrir a feature no seu editor |
| `Alt+1…6` | Features, MRs, Bancos, Vault, News, Fila |
| `Alt+7` | nota nova no Vault |
| `Alt+8` | PRCs |
| `Ctrl+Shift+D` | ligar ou desligar um banco |
| `Alt+N` | nova feature |
| `Ctrl+Shift+1…9` | ir para a feature |
| `Ctrl+Shift+Espaço` | próximo item da fila de atenção |
| `Ctrl+Shift+E` | revisar mudanças da feature |
| `Ctrl+Shift+←/→` | trocar de pane; na borda, entre terminal e revisão |
| `Ctrl+Shift+\` / `Ctrl+Shift+Enter` | dividir o terminal ao lado / embaixo |
| `Ctrl+Shift+L` | mandar a linha marcada no diff para o Claude |
| `Ctrl+Shift+K` | comando por descrição |
| `?` | ajuda da tela atual |

## Como é feito

- **Interface:** [GPUI](https://www.gpui.rs) (o framework do Zed) via `gpui-kit`, sem webview.
- **Terminal:** `alacritty_terminal` com renderizador próprio, rodando o herdr. Abas, splits e detecção de agente vêm do socket dele.
- **GitLab:** tudo pelo `glab`. Toda escrita passa por um único ponto e confere o `id` da resposta.
- **Claude:** interativo no terminal. O revisor (manual e automático), a auditoria e o "Perguntar" rodam em `claude -p --output-format stream-json`, com ferramentas restritas a leitura.

O desenho completo e as decisões de UX estão em [docs/DESIGN.md](docs/DESIGN.md); o andamento, em [CHECKLIST.md](CHECKLIST.md).

## Desenvolvimento

```sh
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
```

- O CI roda fmt, clippy e testes a cada push.
- Os testes que tocam o GitLab usam um `glab` falso. Nada de teste escreve no GitLab de verdade.
