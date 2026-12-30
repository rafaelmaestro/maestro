# Checklist do Maestro

Trabalho em etapas. Uma etapa só começa quando a anterior passou no **Pronto quando**.
Cada item é marcado `[x]` só depois de verificado, não quando o código compila.
Detalhes de cada item: [docs/DESIGN.md](docs/DESIGN.md). Protótipo de UX: [prototype/maestro.html](prototype/maestro.html).

Regras:
- Menor diff que funciona. Nada de abstração "para depois".
- Toda lógica não trivial deixa um teste que quebra se ela quebrar.
- Commits sem coautoria do Claude.
- Tudo que o Maestro cria (worktree, branch, ref, porta, projeto do compose) fica registrado e tem caminho de limpeza.

---

## Etapa 0: Fundação

- [x] `rustup` estável instalado (rustc 1.99.0)
- [x] ambiente reproduzível: `scripts/deps.sh` aqui + `install.sh` do [dotfiles](https://github.com/rafaelmaestro/dotfiles)
- [x] libs de sistema do GPUI instaladas (`scripts/deps.sh`); `vulkaninfo` responde (Intel RPL-S, Mesa)
- [x] crate com `gpui-kit =0.7.0` (traz o gpui e o gpui-component já casados) e `Cargo.lock` versionado
- [x] janela vazia abre com o fundo Dracula
- [x] baseline (`MAESTRO_STARTUP=1`, build dev com dependências em opt-level 2): primeiro frame em ~100 ms (915 ms na primeira execução, com o cache de shaders frio); RSS ~100 MB
- [x] CI no GitHub Actions: `cargo fmt --check`, `clippy -D warnings`, `cargo test` (1ª execução sem cache: 26 min)
- [ ] ~~config.toml~~ adiado: entra quando existir a primeira opção configurável

**Pronto quando:** `cargo run` abre a janela em menos de 300 ms e o CI passa. ✅ concluída em 2026-10-15

## Etapa 1: Terminal (o maior risco)

- [x] PTY rodando `$SHELL` com o env do usuário (o `tty` + `EventLoop` do próprio `alacritty_terminal`; sem `portable-pty`)
- [x] `alacritty_terminal` + renderer de grid no GPUI: 16, 256 e truecolor; bold, italic e underline; cursor block (verificado com screenshot: starship, eza com ícones, ligaduras)
- [x] input: teclas e modificadores, colar (Ctrl+Shift+V, Shift+Insert, botão do meio) com bracketed paste, rolagem do histórico (roda e Shift+PageUp/Down), seleção (simples, palavra com 2 cliques, linha com 3) e cópia (Ctrl+Shift+C e copy-on-select na PRIMARY)
- [x] mouse reporting SGR e X10 para os apps, com arrasto (1002) e movimento sem botão (1003); validado com clique real no herdr
- [x] acentos e teclas mortas no layout `us intl` (ç, é, ã): exigiu patch em `vendor/xim-ctext` (o ibus manda a pré-edição em Latin-1 e a crate derrubava o processo)
- [x] resize propaga para o PTY (SIGWINCH): a grade se ajusta ao tamanho da janela
- [x] parser do `~/.config/ghostty/config` com teste: `font-family`, `font-size`, `font-feature`, `palette`, `background`, `foreground`, `selection-*`, `cursor-*`, `window-padding-*` e `background-opacity`. O `keybind` fica para a Etapa 2 (binds de split viram ações do herdr). O `unfocused-split-opacity` não se aplica: os splits são do herdr, dentro de um terminal só
- [x] grade em pixels inteiros como a do Ghostty (13 pt a 96 DPI: célula 10×22, glifo no tamanho real); cursor vazado sem foco. Conferido com screenshot lado a lado de um Ghostty isolado: colunas alinhadas
- [x] ligaduras e glifos da Nerd Font
- [x] regra de atalhos: com o foco no terminal, Ctrl+tecla vai para o PTY; Ctrl+Shift+letra (e enter, `\`, setas) é do Maestro. Ctrl+Shift+- e Ctrl+Shift+2 seguem como `^_` e `^@`. Conferido com uma sonda de bytes no PTY
- [x] `herdr`, `vim`, `btop` e `lazygit` rodam sem artefato visual (screenshot contra um Ghostty isolado; o braille do btop é desenhado como no Ghostty, não pela fonte)
- [x] Tab e Shift+Tab chegam ao shell (o Root do gpui-kit ligava o Tab à navegação de foco e o autocomplete não funcionava)
- [x] respostas ao app: cores (OSC 10/11/4), tamanho em pixels (CSI 14 t), cópia por OSC 52 (só escrita); variáveis `HERDR_*` removidas para o herdr rodar mesmo com o Maestro aberto de dentro de um pane
- [ ] (por último, opcional) aproximação do `cursor_blaze`

**Pronto quando:** num screenshot lado a lado, Ghostty e Maestro mostram `ls`, `git diff`, o prompt do starship e o `btop` iguais, com diferença só no shader do cursor. Digitar não tem atraso perceptível (medir tecla → pixel).

**Resultado (2026-10-15):** `ls`, `git diff`, prompt do starship, `btop` e `lazygit` iguais ao Ghostty, com duas diferenças conhecidas: o shader do cursor e o tamanho de alguns ícones da Nerd Font, porque o Ghostty encolhe o ícone para caber na célula (ex.: o logo do Ubuntu no starship). Latência medida no build release: da tecla até o frame montado, com eco do zsh, mediana de 5,4 ms (máx. 9,3 ms), mais até um frame para aparecer na tela.

## Etapa 2: herdr + lateral de Features + paleta

- [x] cliente do socket do herdr (protocolo 19): uma conexão por request (o servidor fecha depois de responder). Status de agente não tem evento global, só `pane.agent_status_changed` por pane; a lateral faz polling de `agent.list` a cada 500 ms (`ponytail:`), o que já cobre a reconexão
- [x] shell igual ao protótipo aprovado (conferido lado a lado): barra de título própria com os três pontos (fechar, minimizar, maximizar; arrastar move), modos e Fila, abas do herdr desenhadas pelo Maestro (`1 claude ◐`, `+`, indicador PREFIX), dicas e status (`hoje: US$`). IBM Plex Sans embutida. O que ainda não existe aparece apagado no lugar dele
- [x] lateral na ordem do protótipo: repo · Auditoria · FEATURES · cards (com `US$ · ctx %` lidos do JSONL do Claude) · Nova feature · TERMINAIS · Mudanças/Arquivos (diff da branch contra a base)
- [x] lateral: um card por agente (o seu uso real é um workspace com vários Claudes em abas), agrupado por repo, com branch, glifo de status, tempo, linha de status e filete de atenção; o clique faz `agent.focus`. Ctrl+Shift+1…9 e Ctrl+Shift+Espaço (próximo da fila)
- [x] "Terminais" = workspaces do herdr (`$ ~ · N abas · só terminal`), clique faz `workspace.focus`
- [x] herdr sem o chrome dele: o Maestro usa a sessão própria `maestro` com `~/.config/maestro/herdr.toml` (seu `config.toml` + lateral oculta e barra de abas fixa na linha 0, que o Maestro esconde). A sessão `default` do Ghostty não muda
- [x] binds de split do `ghostty/config` viram as teclas do herdr (prefixo do seu `config.toml`) escritas no PTY, para valer no cliente do Maestro
- [x] reconexão quando o server do herdr reinicia: a lateral retoma sozinha ("herdr: fora do ar" no status) e o cliente é reaberto enquanto sair com erro (servidor caiu); detach (Ctrl+A d) fecha o Maestro como antes
- [x] paleta de comandos (`Ctrl+Shift+P`, ou clique em "comandos"): o `CMDS` do protótipo na mesma ordem, com o atalho ao lado, o mesmo fuzzy e "Feature: <branch>" na busca; Esc ou clique fora fecham. Os comandos de etapas futuras aparecem apagados. Ctrl+Shift+B mostra/oculta a lateral
- [x] tutorial da área (primeira vez): os 4 passos do `TOURS.feat` do protótipo, com destaque e balão; Esc fecha; estado em `~/.config/maestro/state.toml`. O passo 4 termina em "Concluir" até a Nova feature existir
- [x] testes sempre na sessão `MAESTRO_HERDR_SESSION=maestro-test`, nunca na `default`

**Pronto quando:** um `claude` pedindo permissão muda o status na lateral em menos de 1 s, e o clique leva ao pane certo.

## Etapa 3: Features em worktrees, multi-repo e limpeza

- [x] Nova feature (Alt+N, botão da lateral ou paleta), com o diálogo do protótipo: branch, base e prompt → `git worktree add` em `<repo>.wt/<slug>` → copiar os `.env*` ignorados → `workspace.create` no herdr (abas `claude` e `zsh`) → setup do repo (`.maestro.toml` ou lockfile) → `claude` com o prompt. O `worktree.create` do herdr não aceita env, por isso a worktree é do Maestro
- [x] **inventário da feature** em `~/.local/share/maestro/features/<id>.json`: worktrees, branches (e se foram criadas pela feature), porta, projeto do compose e workspace. Gravado antes do herdr, para a Limpeza achar a worktree mesmo se algo falhar. MRs entram na Etapa 5
- [x] `PORT` (3001…) e `COMPOSE_PROJECT_NAME=<repo>-<slug>` únicos por worktree, no env do workspace do herdr; a porta aparece no card
- [x] issue do Jira opcional preenche a branch e o prompt, lida pelo MCP do Atlassian num `claude -p --model haiku` (~US$ 0,01, ~7 s)
- [x] melhor de N: 2 ou 3 tentativas `-a/-b/-c` (modelos opus/sonnet/opus[1m] se pedido), o `compareDlg` do protótipo (modelo, estado, arquivos, custo) e "Ficar com esta", que remove as outras pelo inventário, branch inclusive. A coluna "testes" e o "Ver diff" chegam na Etapa 4
- [x] **multi-repo sob demanda:** "Feature: Adicionar repo…" lista os repos irmãos, cria a worktree na mesma branch só quando pedido, manda `/add-dir` ao Claude da feature e registra no inventário. MRs ligados entre si na Etapa 5
- [x] **concluir feature** ("Feature: Remover a atual…", com o `confirmDlg` do protótipo): fecha o workspace, para o compose (sem `-v`: volume fica), remove a worktree, apaga a branch se mergeada na base, apaga `refs/maestro/<id>/*` e o inventário (libera a porta). Avisa antes do que não está commitado. Conferido num repo descartável: `worktree list` e `branch` voltaram ao estado de antes
- [x] worktree extra que terminou sem nenhuma mudança é removida na conclusão sem perguntar (o aviso só conta o que não está commitado). Teste: feature com repo extra concluída deixa os dois repos como estavam
- [x] comando **Limpeza** ("Feature: Limpeza…" na paleta): lista órfãos (worktree em `<repo>.wt/` sem inventário, inventário sem worktree, `refs/maestro` de feature removida, compose parado cujo arquivo está numa worktree do Maestro, branch local já mergeada) e apaga o que estiver marcado. Branch local e worktree com mudanças vêm desmarcadas. Conferido num repo descartável
- [x] tutorial da área: o passo 4 do tutorial de Features espera o clique em "Nova feature", como no protótipo (que não tem tutorial próprio desta área)

**Pronto quando:** você cria uma feature em `bots-api` + `k8s-configmap`, conclui, e `git worktree list`, `git for-each-ref refs/maestro`, `git branch` e `docker compose ls` voltam exatamente ao estado de antes, nos dois repos.

## Etapa 4: Revisão local (multibuffer)

- [x] diff da worktree contra a base, incluindo não commitados e arquivos novos (painel "Revisar" do protótipo, `Ctrl+Shift+E` ou clique em Mudanças)
- [x] multibuffer: os blocos de todos os arquivos num painel só; dois cliques numa linha editam e Enter salva no arquivo da worktree (`ponytail:` campo de linha única, cursor no fim)
- [x] aceitar e desfazer por bloco (`git apply -R` do bloco), com "Desfazer" no toast (reaplica o patch)
- [x] comentários por linha (`C` ou o `+`) + suas edições → "Enviar ao Claude" (`agent.prompt`) num prompt só, no formato do protótipo. Conferido com `pane.read` no pane do agente
- [x] checkpoints por turno: hook `UserPromptSubmit` só na worktree (`.claude/settings.local.json`, fora do git pelo `info/exclude`; o settings global fica intacto) chama `maestro checkpoint <id>`, que grava uma foto de todos os arquivos em `refs/maestro/<id>/t<n>` sem tocar no índice; seletor de turno no painel; "⏪ Voltar para antes do turno N" com Desfazer. Conferido byte a byte (arquivo novo, apagado e sem newline final)
- [x] testes afetados num split do herdr embaixo do Claude: `jest --findRelatedTests`, `vitest related` ou `cargo test` com os arquivos mudados (`ponytail:` sem o ripwire por enquanto; entra quando a lista de arquivos ficar grande)
- [x] editor de arquivo (o `EditorState` do gpui-component com o realce `hl()` do protótipo): "Abrir no editor" no diff, aba "Arquivos" da lateral e `Ctrl+Shift+O` abrem o arquivo numa aba ao lado de Revisar (● quando sujo), `Ctrl+S` salva, Ln/Col na barra de status. `Ctrl+Shift+L` digita `@arquivo:a-b` (seleção do editor) ou `@arquivo:n` (linha marcada no diff) no Claude da feature, sem Enter. Desvio: o número da linha do cursor fica claro (o gpui-component pinta assim)
- [x] arquivo alterado por fora recarrega sozinho sem edição sua; com edição, banner "Claude alterou este arquivo enquanto você editava" com Ver diff · Manter meu · Aceitar dele (o protótipo não tem; segue o desenho §2.1). Conferido num repo descartável
- [x] tutorial da área: os 3 passos do `TOURS.review` do protótipo na primeira vez que o painel abre

**Pronto quando:** você comenta 2 linhas e edita 1 e o prompt chega no pane certo (conferir com `herdr agent read`), e "voltar turno" restaura os arquivos byte a byte.

## Etapa 5: Pré-voo e ciclo de vida do MR

- [x] **pré-voo** (card "Pré-voo" na aba MR, antes do `/mr`; o protótipo não tem esta tela, então segue os `.card2` dele), com resultado por item. ✓ passou, ✗ barra, – não deu para checar (não barra e nunca aparece como ✓):
  - branch atualizada com a base (`git fetch` + commits atrás de `origin/<base>`)
  - testes afetados verdes (o mesmo comando do botão da Etapa 4)
  - lint e typecheck (`npm run lint/typecheck/tsc` do `package.json`; `cargo clippy` em repo Rust). `ponytail:` sem `.maestro.toml` até algum repo precisar de outro comando
  - Sonar local: `claude -p --model haiku` com o MCP `analyze_code_snippet` em até 10 arquivos mudados (~US$ 0,02), na worktree (o container do MCP monta o diretório atual) mas com `--setting-sources user --no-session-persistence`, para não virar turno nem custo da feature. Barra só bug, vulnerabilidade, bloqueante ou crítico; o resto aparece como aviso. Com vitest e `ctbz-check` no PATH, também `ctbz-check sonar-vitest`. Todo item tem teto de tempo (testes e lint 10 min, fetch 30 s, Sonar 3 min): estourou, vira "não deu para checar"
  - nenhum segredo nas linhas novas (tokens do GitLab/GitHub/Slack/AWS/Google, chave privada, `password = "…"` literal), olhando o que o `/mr` commitaria (worktree inteira, não commitados e arquivos novos). `ponytail:` gitleaks quando estiver instalado
  - nenhum arquivo proibido (`.env*` menos `.env.example`, `node_modules`, `dist`, `build`, `target`, `coverage`, `.next`)
- [x] o `/mr` só roda com o pré-voo verde: o botão manda o `/mr` sozinho quando tudo passa; com item vermelho há "Abrir mesmo assim", que manda `/mr Registre na descrição do MR que o pré-voo passou com override em: …`. O `/mr` digitado no terminal também passa pelo pré-voo: o hook `UserPromptSubmit` da worktree bloqueia (`decision: block`) se os arquivos atuais não são os que passaram (árvore da foto gravada em `<id>.preflight`); qualquer erro do hook deixa passar
- [x] aba MR da feature (o `renderMRTab` do protótipo): cabeçalho com "Abrir no GitLab", pipeline (job que falhou), quality gate do Sonar (o job `sonar`/`sonar-merge-request`, que roda com `sonar.qualitygate.wait=true`; sem ele, "sem Sonar neste pipeline") e comentários de revisores (discussões abertas de outras pessoas; os resumos do GitLab Duo e dos bots `group_…_bot_…` ficam de fora, os comentários de linha deles entram). Tudo pelo `glab api` com o login do glab, só leitura, a cada 20 s com a aba aberta. Remoto que não é GitLab e glab sem login têm estado vazio próprio. O card da lateral ganhou o `mrSum` (`· !42 CI✗ Sonar✓ 1 coment.`)
- [x] botões que chamam a skill certa: "Diagnosticar com /pipe" (`/pipe <link do job>`), "Mandar N pro Claude (/comentario)" (`/comentario !iid`), "Pedir ao Claude para cobrir" e "Abrir MR draft com /mr"
- [x] merge detectado (a lateral relê os MRs a cada 60 s) → "!N foi mergeado. Remover a worktree X?" com o aviso da conclusão da Etapa 3, para a feature do MR mesmo em segundo plano, uma vez por MR (gravado em `<id>.merged`, sobrevive ao reinício; os comentários já enviados ficam em `<id>.sent` e saem da fila e do card). O "Histórico do vault atualizado" do protótipo fica para a Etapa 7
- [x] tutorial da área: o passo do `TOURS.mrtab` no primeiro card da aba

Conferido com um `glab` falso no PATH do app de teste (CI vermelho, sem MR, mergeado), sem tocar no GitLab: o token `glpat-…` montado num arquivo novo e um `.env.local` barram o pré-voo, e o `/mr` só sai pelo override; o hook bloqueia `/mr` sem pré-voo e volta a bloquear depois de qualquer edição.

**Pronto quando:** um MR de teste com um token falso no diff é barrado no pré-voo, e um CI vermelho aparece na aba MR com "Diagnosticar com /pipe".

## Etapa 6: Atenção

- [x] fila de atenção (o `attention()` do protótipo): permissão > CI e Sonar vermelhos > comentários novos, prontas pra revisar e tentativas prontas para comparar > contexto ≥ 80%. "Fila N" no título abre a paleta da fila com o `.pr` colorido por prioridade; `Ctrl+Shift+Espaço` vai ao primeiro item e o toast diz quantos faltam. Cada item leva ao lugar certo (o pane, a aba MR, o painel Revisar, a comparação). `ponytail:` MR alheio, auditoria e daily entram com as Etapas 8, 9 e 7
- [x] mascote no app (o `notify`/`nextMascot` do protótipo): as poses `front`/`blink`/`happy` com as cores do `poses.py`, ? roxo ou ✓ verde, card com a feature, "clique para ir · Esc dispensa · +N na fila", pulo, piscar a cada 450 ms, entrada e saída em passos. Aparece quando uma feature que você não está olhando pede permissão ou termina (com a janela fora de foco também). O clique foca o pane, ir para a feature por qualquer caminho dispensa, o Esc dispensa antes de chegar ao terminal. O som segue o `~/.config/claude-mascot/config.json` (`pw-play`), mas fica mudo com o plugin claude-mascot ligado, porque ele já toca o som do mesmo pedido; fora do foco o plugin continua cuidando do desktop
- [x] permissões que aprendem: hook `PermissionRequest` na worktree (`maestro perm <id>`, só anota) conta pedidos por repo e regra (`Bash(<2 palavras>:*)`, como o `learnPerm`); com 5 na semana, o `choiceDlg` do protótipo: "Agora não", "Só pra mim (.claude/settings.local.json)" (vale para as worktrees abertas do repo e entra nas próximas pelo `install_hook`) e "Para o time (.claude/settings.json, vai no git)" (na worktree da feature que pediu). A pergunta não volta. `ponytail:` conta pedidos, não aprovações (o hook não sabe a resposta); 5 é o `LEARN_AFTER`
- [x] custo e contexto por feature lidos do JSONL da sessão (no card desde a Etapa 2), com `ctx N% ⚠` laranja a partir de 80% e o item "contexto" na fila

Nota: os hooks rodam o binário do próprio Maestro; o build de debug (1 GB) leva ~1,5 s só no `execve` nesta máquina, o de release não.

**Pronto quando:** uma permissão numa feature de fundo mostra o mascote, e o clique foca o pane certo.

## Etapa 7: Vault

- [x] parser do `~/vault` (ou `MAESTRO_VAULT`): notas por pasta menos `templates/`, frontmatter, `[[links]]` (com `|apelido` e `#seção`) e backlinks. `ponytail:` relido quando muda alguma data de arquivo (a cada 2 s), sem o crate `notify`
- [x] modo Vault (o `renderVaultTree`/`renderVaultMain` do protótipo, no título Features · MRs · Vault e na paleta): busca, Grafo, Hoje, Atividade, notas por pasta com `←N` menções; a nota renderizada (frontmatter numa linha, títulos, listas, `código` em mono, **negrito**, `[[links]]` clicáveis, quebrados em laranja), "Editar" → "Salvar no vault", "No contexto das features" (nota de repo), "Links desta nota" e "Mencionado em". Hoje marca `[x]` com um clique e o "Gerar resumo do dia" só grava com "Salvar na daily"; sem daily do dia, "Criar daily de hoje" a partir do template
- [x] toda feature nova recebe `repos/<repo>.md` e as notas que ela linka: o Maestro grava `<id>.context.md` e o `claude` da feature abre com `--append-system-prompt "$(cat …)"`
- [x] escritas permitidas pelo `vault/CLAUDE.md`: MR aberto → linha no Histórico de `repos/<repo>.md` (criada do template se faltar) no formato que já está lá (`- data: MR !N \`branch\` — título (aberto)`); mergeado → tira o "(aberto)" e marca `[x]` na tarefa da daily que cita a branch, o `!N` ou a chave do Jira. Uma vez cada (`<id>.hist`). Toda escrita vai para a Atividade (`vault-activity.log`) e para o toast com Desfazer. `decisions/` de gotcha é o Claude quem escreve (ele segue o contrato); o Maestro observa o vault o tempo todo, mesmo fora do modo Vault, e toda nota criada, mudada ou apagada fora dele entra na Atividade como "(fora do Maestro)", com Desfazer. O log de um `MAESTRO_VAULT` de teste é outro arquivo
- [x] grafo (o `mountGraph` do protótipo): notas, links, quebrados tracejados, features `⎇` e MRs `!N` ligados ao repo; cor por pasta, tamanho pelo número de links, anel na nota atual; hover destaca vizinhos, arrastar nó e fundo, roda = zoom, clique abre a nota ou foca a feature; busca, "só <repo> (2 saltos)", links quebrados, features e MRs; a primeira abertura já vem calculada e enquadrada. `ponytail:` O(n²) por passo, Barnes-Hut a partir de ~500 notas
- [x] tutorial da área: os 3 passos do `TOURS.vault` na primeira vez no modo Vault

Conferido numa cópia do vault (`MAESTRO_VAULT`): a feature nova de um repo `bots-api` abriu o Claude com `--append-system-prompt` e a nota dele; o MR aberto escreveu a linha com "(aberto)", o merge tirou o "(aberto)" e marcou a tarefa da daily que citava o `!77`.

**Pronto quando:** uma feature nova traz a nota do repo no contexto, e um merge escreve a linha certa no Histórico.

## Etapa 8: MRs de outras pessoas + revisor

- [x] inbox (o `renderInbox` do protótipo, modo MRs no título e "Ir para: MRs"): Para revisar (`reviewer_username`), Meus e o grupo (`MAESTRO_MR_GROUP`, padrão `ctbz/experts`, paginado); selo de CI lido do detalhe de cada MR; "novo", "revisado" e "commits novos" pelo `~/.mr-review-seen` (o mesmo do script, então as revisões do cron contam); `j`/`k`, Enter, `/`, `R`; relê a cada 60 s. Conferido lendo o GitLab de verdade. `ponytail:` "+N commits" sem o N (precisaria de uma chamada de compare por MR)
- [x] diff do MR com as threads (resolver/reabrir) e rascunho manual (`C` ou `+` na linha, Editar/Descartar), "Arquivos do MR" na lateral, "Descartar todos" e "Publicar review" com a confirmação do protótipo
- [x] revisor (port do `~/mr-review.sh`), com as 11 armadilhas cobertas por teste (`mrs::tests::armadilhas_do_script`):
  - [x] `old_line` em linha de contexto (o awk do script, com `\ No newline`)
  - [x] header `Content-Type` (toda escrita passa por `mrs::write`)
  - [x] sucesso = status ok **e** `.id`
  - [x] fetch de `refs/merge-requests/N/head`
  - [x] colisão de basename
  - [x] gate de pipeline (aviso na gaveta)
  - [x] dedup por todas as notas existentes, GitLab Duo e bots inclusive
  - [x] fallback para nota geral quando a linha está fora do diff (achado desmarcado, `arquivo:linha` no corpo)
  - [x] MR fechado ou merged não publica
  - [x] pular sha já revisado (e "Só commits novos desde a última revisão" quando o sha mudou)
  - [x] rubrica + ferramentas restritas
- [x] saída via `--json-schema` (`result.structured_output`), progresso por `stream-json --verbose` na gaveta "Revisão Claude", achados marcáveis viram rascunhos. Worktree do MR em `~/.cache/maestro/wt/<path>/<iid>`, clone base em `MAESTRO_REPOS` (padrão `~/repos-ctbz`). O parser foi conferido com uma saída real gravada em `src/fixtures/`; a gaveta não rodou de ponta a ponta num MR (custa uma revisão de verdade)
- [x] publicar como uma review só: cada rascunho vira draft note e um `bulk_publish` solta tudo; se algum falha, nada é publicado e os que entraram não são reenviados na próxima tentativa; commit novo no MR depois do rascunho deixa ele vermelho com "Publicar como nota geral"; avisa se você tem rascunhos seus no GitLab feitos fora do Maestro (o `bulk_publish` leva junto); "Descartar todos" apaga os draft notes já criados. Testado contra um `glab` falso que grava cada escrita (`publica_como_uma_review`)
- [x] tutorial da área: o passo do `TOURS.mrs` na lista

**Falta (precisa de você):** o "Pronto quando" mexe no GitLab de verdade e notifica gente, então não rodei. Para conferir: abrir um MR de teste seu, comentar com `C` numa linha adicionada e numa de contexto, Publicar, e ver no GitLab os dois inline e uma notificação só.

**Pronto quando:** num MR de teste, um comentário em linha adicionada e outro em linha de contexto aparecem inline no GitLab, e a review gera uma notificação só.

## Etapa 9: Auditoria

- [x] relatório salvo por sha (`.maestro/audits/<sha>.json`, fora do `git status` pelo `info/exclude`); abrir o projeto nunca roda auditoria, só lê o relatório e o `git`
- [x] incremental (diff desde a última + vizinhos de 1 salto; sem relatório, pede o sha) e completa, com estimativa e `--max-budget-usd` dividido entre as duas passadas
- [x] verificação adversarial (segunda passada com todos os achados) + dedup contra work items deste repo, dos irmãos (mesmo `squad:` no vault) e as decisões do vault; rede de segurança em código (`audit::dedup`, testada com os títulos reais do email-service)
- [x] achados marcáveis, prévia editável, "abrir N work items" com confirmação (só pelo `mrs::write`), "não é problema" persistido em `.maestro/audit-ignore.json` com desfazer
- [x] "Corrigir em feature" a partir do work item (`fix/<iid>-slug`, sem commitar)
- [x] tutorial da área, card na lateral, fila de atenção, status bar, paleta e resumo do dia
- [x] dados de produção via `gcloud`/`kubectl` só de leitura (`audit::PROD_READ`; escrita negada, conferido); ponytail: sem séries do Cloud Monitoring, o `gcloud` não lê

**Pronto quando:** a incremental no email-service desde um sha antigo não devolve nenhum dos #15 a #50 como "novo".

Verificado em 2026-10-15: incremental num clone do email-service desde `74cf8d2` (49 commits, 79 arquivos), US$ 1,66 de 4. Voltaram 2 achados, nenhum dos #15–#50 (P1 `jobId` fixo do dispatch deixa o reprocess de FAILED sem efeito; P2 cardinalidade da label `application` das métricas). GitLab só lido; escrita bloqueada por um `glab` falso. Essa corrida ainda usava `--setting-sources user`; o `--restricted` (com `--json-schema` e o `npx` negado) foi conferido depois com chamadas de centavos.

---

## Rodada 3: LSP, revisão de MR completa, foco, colunas e extras

**0. Preparação**
- [x] checklist criado
- [x] instalar `typescript-language-server`/`typescript` (npm -g) e `rust-analyzer` (rustup)

**A. Protótipo (portão: só implemento a UI nova depois da sua aprovação)**
- [x] MR: Aprovar/Remover aprovação, Merge (apagado com motivo) e diálogo de merge
- [x] MR: Lado a lado | Unificado (tecla S; Ctrl+Alt+D é do GNOME), Ocultar gerados (N), Expandir/Colapsar todos
- [x] MR: arquivo colapsável na lista e no cabeçalho, pílula "gerado"
- [x] MR: Responder → rascunho dentro da thread; seção Discussões; threads em linha removida
- [x] inbox com ponto de novo/nova resposta; toast de notificação
- [x] editor: diagnóstico, hover, completar, faixa "sem servidor", problemas na status bar
- [x] nova feature: Outros repos e Em cima de; lateral com grupo multi-repo e pilha
- [x] blame na linha, aba Histórico, paleta de tarefas, painel Problemas
- [x] painel Perguntar ao Claude; Ctrl+Shift+K comando por descrição
- [x] modo News e Resumo do dia
- [x] abas de arquivo do editor com × (● quando há alteração; o segundo × descarta) e divisas arrastáveis entre colunas e na gaveta, que já existiam no app
- [x] screenshots conferidos e artifact republicado
- [x] aprovado por você (2026-10-15)

**B. Foco por setas e colunas**
- [x] Ctrl+Shift+→ no pane mais à direita foca o editor (com vizinho, troca de pane no herdr); Ctrl+Shift+← no editor ou na aba Revisar volta ao terminal
- [x] seleção por palavra no editor em Shift+Alt+←/→ (o GNOME usa Ctrl+Shift+Alt+←/→ para mover a janela de workspace, então esse nunca chegaria ao app)
- [x] lista de arquivos do MR redimensionável (o centro do MR não estoura mais a janela quando fica estreito)
- [x] lateral do Vault redimensionável
- [x] gaveta do MR redimensionável
- [x] conferido no app de teste

**C. Revisão de MR**
- [x] `diff::side_by_side` + teste
- [x] `diff::boilerplate` + teste
- [x] `mrs::approve`/`unapprove`/`merge` + rascunho de resposta (`in_reply_to_discussion_id`), cobertos no teste do glab falso
- [x] lado a lado (padrão, salvo) e unificado
- [x] colapsar/expandir por arquivo e todos
- [x] filtro de boilerplate com seção "Gerados (N)"
- [x] Discussões gerais, threads em linha removida, Responder
- [x] Resolver fora da thread de UI
- [x] Aprovar e Merge no cabeçalho, com confirmação
- [x] conferido no app de teste (MR real só leitura; escrita no glab falso)

**D. Notificações de MR**
- [x] polling desde a abertura do app
- [x] `mr_notify` (MR novo, resposta a nota minha, sem renotificar) + teste
- [x] toast com Abrir + ponto na inbox
- [x] `notify-send` com ação Abrir quando a janela está fora de foco (disparo conferido; o clique em "Abrir" na notificação do GNOME não deu para automatizar)
- [x] conferido no app de teste

**E. LSP**
- [x] `lsp.rs`: processo, JSON-RPC, initialize, diagnósticos + teste do enquadramento
- [x] didOpen/didChange/didSave/didClose no editor
- [x] completar, hover, ir para definição (F12, inclusive outro arquivo), code actions. O Ctrl+clique não navegou no teste; ficou F12
- [x] diagnósticos no editor e contagem na status bar
- [x] faixa com o comando de instalação quando falta o servidor
- [x] conferido num clone TS (erro proposital, hover, completar, definição) e num `.py`

**F. Extras**
- [x] F1 feature multi-repo (worktrees, lateral, revisão por repo, aviso de env fora do configmap, remoção). Por decisão sua, os outros repos não aparecem mais na criação: entram depois, pela paleta "Feature: Adicionar repo…". "Relacionados" no MR depende do `/mr` seguir o contexto
- [x] F2 blame na linha (com MR de origem) e aba Histórico ("Abrir MR !n" sem teste contra remote real)
- [x] F3 tarefas por repo num split + painel Problemas (matcher com teste)
- [x] F4 Perguntar ao Claude sobre um trecho (só leitura, com continuação)
- [x] F5 MRs empilhados (rebase, Mover para main) + teste da decisão
- [x] F6 Ctrl+Shift+K: comando por descrição, digitado sem executar
- [x] F7 News do daily.dev (perfil local, pontuação com teste, reordenação diária, modo News, Resumo do dia). Bookmark testado só com curl falso

**Pendente com você:** aprovar e dar merge de verdade num MR de teste seu; clicar "Abrir" numa notificação real do GNOME.

---

## README

- [x] ambiente demo isolado (repos `loja-api`/`infra-config`, vault, MR fictício via glab falso, News por fixture)
- [x] print hero
- [x] GIFs das principais: features e terminal; revisão da feature; editor com LSP; MRs
- [x] prints das demais: Perguntar ao Claude e Ctrl+Shift+K; tarefas e Problemas; pilha e repo extra; vault; auditoria; News
- [x] README em PT-BR: o porquê, funcionalidades, instalação, configuração, atalhos, arquitetura, desenvolvimento
- [x] varredura: nenhuma menção à empresa no texto nem nos frames; sem token; mídia ≤ 25 MB
- [x] commit, push, CI verde, ambiente demo apagado (CI conferido após o push)

---

## Issues da auditoria (GitHub #1–#12)

- [x] #1 revisor de MR com `--setting-sources user` e `--strict-mcp-config` (o `.claude/` do MR não carrega)
- [x] #2 testes afetados com `sh_quote`
- [x] #3 `--paginate` lido em stream, sem `][` → `,`
- [x] #4 Ctrl+S relê o disco e abre o aviso de conflito
- [x] #5 auditoria prod sem `kubectl get` (bloqueado em `--disallowedTools`)
- [x] #6 `notify-send -A` numa thread do SO
- [x] #7 PID do revisor zerado no `Done`
- [x] #8 `--max-budget-usd` no revisor (2.00) e no Perguntar (0.50)
- [x] #9 `pw-play`/`xdg-open` colhidos (`spawn_reaped`)
- [x] #10 falha no `install_hook` vira toast
- [x] #11 inventário com escrita atômica e log de JSON inválido
- [x] #12 actions fixadas por SHA + Dependabot

## Bancos (túneis dos aliases do zsh)

- [x] Protótipo: tela global Bancos (Alt+6), filtros, seletor Ctrl+Shift+D, indicador na barra de status
- [x] `tunnels.rs`: lê os aliases do zsh que rodam cloud-sql-proxy/port-forward, porta e alvo, liga (grupo de processos próprio, log em ~/.cache/sql-proxy) e desliga (quem escuta na porta)
- [x] `tunnels_view.rs`: lista com status (de pé, subindo, caiu com a última linha do log), Copiar host, Ver log, Desligar todos
- [x] Shell: modo no título com contagem, Alt+6, Ctrl+Shift+D, comandos na paleta, dicas, "N bancos" na barra de status
- [x] Teste no app com aliases falsos: liga, cai, desliga, sobrevive ao fechar o app e é reconhecido ao reabrir
- [x] Ligar todos: botão na barra (quando há parado) e "Banco: ligar todos" na paleta; liga só desligados/caídos, de qualquer ambiente, com um toast de resumo
- [x] Ao abrir o Maestro, sobe todos os parados depois da primeira checagem de portas (não reinicia nem zera o log de quem já está de pé); a sessão de teste (`MAESTRO_HERDR_SESSION`) não sobe nada
- [x] Teste no app com aliases falsos: na sessão de teste nada subiu sozinho; "Banco: ligar todos" subiu os 2 parados e manteve o PID do que já estava de pé
- [x] Abertura real em 2026-11-16: os 10 túneis parados subiram sozinhos e os 3 de pé mantiveram o PID (sem reinício). Clique em Ligar todos e o comando a partir de Features seguem sem conferência visual
- [ ] Republicar o artifact do protótipo com o botão Ligar todos

## Árvore de arquivos editável (extensão: o protótipo não cobre)

- [x] Protótipo: menu do botão direito (Novo arquivo, Nova pasta, Renomear, Excluir) e campo em linha na aba Arquivos
- [x] `changes.rs`: criar, renomear e excluir com o caminho preso à worktree (recusa vazio, absoluto, `..`, existente) + teste
- [x] Lateral: menu no botão direito, campo em linha, pasta vazia recém-criada aparece na árvore
- [x] Shell: arquivo novo abre no editor; Excluir pede Confirm vermelho
- [x] Editor: abas seguem o renomear e fecham no excluir; aba suja bloqueia com toast
- [x] Teste no app num repo descartável
- Desvio: no protótipo o Renomear já seleciona só o nome; no app o campo (`TextField`) não tem seleção, o cursor fica no fim e apaga com Backspace

## Editor completo e simples (extensão: o protótipo não cobre)

- [x] Protótipo: itens novos no menu da árvore, destaque ao arrastar, campo "Ir para linha", busca no projeto na aba Arquivos, atalhos na ajuda
- [x] Busca no arquivo (Ctrl+F/Ctrl+H, já vem do componente) com o tema escuro; "Replace"/"Replace All" ficam em inglês (o componente não tem tradução pt)
- [x] Árvore: Copiar, Recortar, Colar, Duplicar e Copiar caminho (menu e Ctrl+C/X/V com a árvore em foco); colar com nome livre (`x cópia.ts`); pasta não entra nela mesma + teste
- [x] Árvore: arrastar e soltar move para a pasta (no vazio vai para a raiz); abas seguem
- [x] Árvore: teclado (↑/↓, →/←, Enter, F2, Delete)
- [x] Editor: Ctrl+/ comenta, Alt+↑/↓ move linha, Ctrl+G vai para a linha, Ctrl+W fecha a aba, Ctrl+Tab troca de aba (Ctrl+Z desfaz cada um)
- [x] Busca no projeto: campo no topo da aba Arquivos (`git grep`), clique abre na linha
- [x] Ajuda (?) e paleta com os atalhos novos
- [x] Teste no app num repo descartável
- Desvios do protótipo: o "Ir para a linha" não mostra o intervalo (1–N); ao arrastar acende só a pasta sob o mouse (no vazio, a lista inteira, mais fraca); o termo achado só é marcado quando o minúsculo da linha tem o mesmo tamanho
- Fora desta rodada: formatar, renomear símbolo (LSP), dobrar código, dividir o editor, Ctrl+D (o gpui-base não expõe adicionar seleção), multi-cursor por Ctrl+Alt+↑/↓ (o sistema pega o atalho)

## Vários repos por sessão e pré-voo que pede ao Claude (extensão: o protótipo não cobre)

- [x] Protótipo: faixa de repos no painel da direita e "Pedir ao Claude para corrigir" no pré-voo
- [x] Pré-voo sem falha falsa: base main/master descoberta e PATH do zsh (nvm) nos comandos
- [x] Sessão: repos tocados pelos Edit/Write do Claude + worktrees da feature multi-repo + teste
- [x] Painel: uma revisão por repo, faixa para trocar (mantém aba e rascunhos), envio ao Claude certo com "No repositório …"
- [x] Pré-voo: "Pedir ao Claude para corrigir" com o fim da saída; `/mr` de outro repo leva o caminho; gate aceita carimbo por repo + teste
- [x] Teste no app com dois repos descartáveis (o gate do `/mr` por repo só nos testes: o teste não tinha feature do Maestro)

## Card do Jira e planejamento (extensão: o protótipo não cobre)

- [x] Protótipo: Nova feature sempre em modo plano ("Ready to code?" antes de implementar)
- [x] Protótipo: aba Card (editar título e descrição, vincular ou criar card, sub-tasks existentes, propostas do plano com caixa, tipo, título e SP, "Abrir N no Jira")
- [x] Protótipo: status de cada sub-task editável (fluxo real do PRD) e a de Desenvolvimento `[repo]` vai para Pull Request quando o MR do repo abre
- [x] App: Claude da feature em `--permission-mode plan`, com a key do Jira no inventário e o pedido do bloco ```subtasks no prompt
- [x] App: aba Card lendo e editando pelo MCP do Atlassian (vincular, criar, salvar, status das sub-tasks e Pull Request quando o MR do repo abre), propostas lidas do plano, `/subtasks` com a lista marcada — só testes de unidade (parsers do Jira, plano no JSONL, comando); falta o teste no app com o Jira real
- Desvios do protótipo: tipo do card e das propostas trocam no clique (sem select); o status abre a lista das transições que o Jira permite agora, não o fluxo inteiro; sem "Desfazer" no toast do status; "Desvincular" sem confirmação; "+ sub-task" não foca a linha nova; o texto do criar não cita a squad; o card relê o Jira a cada 60 s (um `claude -p` com haiku)

## Work item aberto pela auditoria

- [x] Protótipo: work item aberto mostra o texto do GitLab e os comentários; Abrir no GitLab, Won't do (motivo opcional, label `wont-do`, fecha e entra no audit-ignore; desfazer e Reabrir), Comentar e Iterar com o Claude (nova Correção sugerida, Atualizar o work item ou Descartar)
- [x] Ler o work item e as notas do GitLab ao abrir o achado
- [x] Abrir no GitLab
- [x] Won't do com motivo no diálogo, desfazer no toast e Reabrir
- [x] Comentar
- [x] Iterar com o Claude (só leitura) e Atualizar o work item (troca só a Correção sugerida e comenta)
- [x] Teste no app com `glab` e `claude` falsos (Abrir no GitLab não clicado: abriria o navegador)

## Nova feature redonda e Resumo do dia contido

- [x] Protótipo: `@` menciona pasta/arquivo no prompt, link do Jira colado vira a chave, erro do Jira curto com ↻, prompt rola, rótulos quebram
- [x] `TextField` com o input do gpui-component: colar, copiar, selecionar, setas, Home/End, Ctrl+A (vale para todos os formulários)
- [x] Nova feature: nada passa da borda do modal (rótulos de "Ao criar", preview, altura máxima)
- [x] Nova feature: colar o link do Jira (`/browse/KEY`, `selectedIssue=`)
- [x] Nova feature: Jira indisponível tenta de novo uma vez e mostra uma linha com ↻
- [x] Nova feature: `@` menciona caminho do repo no prompt, os outros repos (`MAESTRO_REPOS`) e qualquer caminho do disco com `/` ou `~`
- [x] Resumo do dia: título em uma linha curta, retweet repetido sai, lista com altura máxima
- [x] Teste no app (sessão `maestro-test`, repo descartável)
- Desvios: o diálogo não ganhou rolagem própria (o prompt para em 10 linhas e cabe na tela); colar logo depois de um texto longo só rola até o cursor na próxima tecla (gpui-component)

## Notas

- [x] Protótipo: notas dentro do Vault (seção Notas, + Nova nota, Alt+7), Editar | Ver com o Markdown renderizado, salva sozinho, Formatar com IA com Desfazer
- [x] `notes.rs`: nome do arquivo pelo `# título`, formatar com `claude -p` (haiku, sem ferramentas)
- [x] Vault: seção Notas e + Nova nota (o arquivo nasce no Enter do título)
- [x] Vault: Editar | Ver em toda nota, salva sozinho, "editado por você" na Atividade ao sair da edição
- [x] Vault: Markdown com listas numeradas e aninhadas, blocos de código, citação e `###`
- [x] Vault: ✦ Formatar com IA (Ctrl+Shift+F) com Desfazer; Alt+7 abre uma nota nova
- [x] Teste no app (sessão `maestro-test`, vault temporário)
- Desvios: o nome do arquivo sai do título só na criação (renomear o título depois não renomeia o .md); o Desfazer do "editado por você" volta a sessão de edição inteira

## Vigia de MR

- [x] Protótipo (local, `prototype/maestro.html`): card "Claude vigiando" na aba MR, fluxo simulado no `mrOpen` e "parei de tentar o pipe" na fila de atenção
- [x] `mr_watch.rs`: estado persistido com baseline, eventos (pipe falho, threads novas, revisão depois do verde), limite de 3 tentativas por job e prompt
- [x] `MrsView::refresh` emite seus MRs abertos; o vigia roda o revisor (`mrs::review`) uma vez por MR depois do verde
- [x] Shell: MR → worktree da feature (inclui fatias `<branch>-n`), não digita com o agente em Blocked, commit só depois que o Claude recebeu
- [x] Aba MR: linha de status do vigia
- [x] Permissões: `Bash(git push:*)` e `Bash(glab api:*)` liberados no `~/.claude/settings.json` para os agentes em background (e anotado no README)
- [x] Teste no app (sessão `maestro-test`, glab falso, claude → cat): pipe, revisor depois do verde, threads, Blocked segura, 2 MRs da mesma worktree um por vez, desistência na Fila
- [x] MR aberto por Claude solto (fora de feature): o vigia acha a sessão pelo `glab mr create` no transcript e manda para aquele pane
- [x] Fim do ciclo tira o MR do draft: revisor sem achados → o Maestro tira; com achados → o agente tira depois de corrigir com o pipe verde
- [x] Pipe verde tira do draft na hora, sem esperar o revisor (os bots de IA só comentam fora do draft); `/mr` também espera o verde e tira
- Desvios: o artifact do protótipo não foi republicado (o local tem o card e o fluxo simulado); o revisor usa a mesma rubrica do "Revisão Claude", escrita para MR de outra pessoa; o nome do agente (`description` no Agent, reaproveitado via ListAgents/SendMessage) só foi testado com um `cat` no lugar do Claude

## Revisor IA

- [x] Protótipo: aba "IA" no MRs (aprovado pela IA, revise você, pediu mudanças, na fila, revisando, pulado), gasto do dia e Pausar, relatório com checks por dimensão e afirmações de produção conferidas no banco; artifact republicado
- [x] Aprovação do protótipo pelo Rafael (devops = prefixo `ctbz/devops/`)
- [x] Skill do revisor no repo (`include_str!`): injeção no texto do MR, subagente por dimensão + passada adversarial, claims de produção, `.gitlab/duo/mr-review-instructions.yaml`; a rubrica do `~/.claude` vira só regra de tom do comentário
- [x] SCHEMA com `verdict`, `confidence`, `summary`, `checks`, `claims`, `category`; parse com default (fixture antigo continua passando)
- [x] `claude_args`: subagente (nome conferido num smoke run), teto ~US$ 4, dbx só com conexão em `read_only_connections`
- [x] Gaveta manual mostra veredito, checks e claims
- [x] `maestro sql-guard` (hook PreToolUse): só conexão da lista, sem `session_id`, só SELECT/WITH/EXPLAIN; testado com claude real (DELETE e PRD fora da lista barrados)
- [x] Smoke run num MR real (DEV - experts_nfs): US$ 0,71, 8 checks, claims `unverified` → needs_human
- Desvios: o modelo não abriu subagentes no smoke run (fez numa passada só); claims de produção testados só no DEV (leitura de PRD barrada nesta sessão)
- [x] Config `~/.config/maestro/ai-review.json` (JSON: sem crate de toml) e estado `ai-review.json` (fora do `mark_seen`)
- [x] Quem você segue no GitLab (`users/:id/following`), relido a cada hora
- [x] Fila automática: reviewer + grupo, sha nova, CI verde, fora de draft, teto diário, uma por vez, lock por worktree
- [x] `may_approve` em Rust: veredito, confiança, sem blocker/major, claims confirmados, sha revisada, sem unapprove seu, fora de `never_approve`, autor seguido
- [x] `changes` + `auto_comment`: publica achados dentro do diff numa review só; resto em rascunho
- Desvios da fila: uma revisão por volta de 60 s do polling (lock global no `mrs::review`, divide com a gaveta e o vigia); incremental só depois de um `approve`; sem teste de ponta a ponta com glab falso (o `worktree()` clona de verdade): gate e decisão têm testes puros
- [x] Aba "IA" no app (pills, motivo, gasto do dia, Pausar/Retomar grava o `enabled`, Enter abre o relatório salvo); "revise você" também em Para revisar; notificação
- [x] Teste no app (sessão `maestro-test`, glab que recusa `-X`, estado de exemplo com MRs reais, revisão automática pausada)
- [ ] Primeira aprovação real com o Rafael olhando (`enabled: true` no `~/.config/maestro/ai-review.json` + `read_only_connections`)

- [x] Comenta sozinha sempre que há achado que passa na barra, mesmo quando pede revisão manual, sem limite de quantidade
- [x] Botão "Revisar agora" (roda o próximo da fila na hora, mesmo pausada) e "⟳ revisando proj !iid" na barra
- [x] Pill "⟳ revisando" em todas as abas; fila encadeia o próximo assim que uma revisão acaba
- [x] Revisão que falhou espera 1 h antes de tentar de novo; worktree com .git quebrado é refeita

- [x] Notificação curta ("proj !iid · revise você · N comentários publicados"); toast com largura máxima e quebra de linha

- [x] Por MR na aba IA: "Revisar agora" (A), mesmo já revisado, em draft ou com CI vermelho; "Pular" (X) some até commit novo

- [x] "Abrir no GitLab" na linha selecionada da aba IA

- [x] Rascunhos criados do relatório salvo da aba IA usam a sha revisada (antes saíam sem sha e a publicação recusava com "commit novo")

- [x] Comentários pendentes de MRs já revisados saem do relatório salvo (sem rever; pula se você já comentou); pill "comentou · N"; na aba IA, o que você fez no MR vale mais que "revise você"

- [x] Não aprova com threads abertas: pede no MR para resolverem e aprova sozinha quando resolvem (mesma sha); "aprovado pela IA" aparece em todas as abas

- [x] Afirmação só segura a aprovação quando é crítica (a mudança depende dela); crítica sem acesso ao banco avisa "sem acesso ao banco para validar · rode de novo"

- [x] Antes da revisão com banco, abre sozinha o proxy (alias do zsh) da porta de cada conexão liberada, lida pelo `dbx_list_connections`
- [x] Aba IA do mais recente para o mais antigo (data de abertura) e sem os que você já revisou ou a IA aprovou

- [x] Botão ↻ na barra da inbox de MRs (o do protótipo), além do R

- [x] Pedido de resolver threads sai como nota comum (draft publicado virava thread e segurava a aprovação); título longo da gaveta não empurra o × para fora

- [x] Confiança sai do gate (fica só no relatório); MRs barrados só por ela passam no gate de novo pelo relatório salvo
- [x] Infra no diff (Terraform, Pub/Sub, IAM) não segura a aprovação sozinha: completa e certa aprova; faltando algo vira achado `major` e comentário
- [x] Commit novo depois da aprovação da IA: se a nova revisão não aprova (comentou, threads abertas, revise você), a IA tira a própria aprovação
- [x] `minor` segura a aprovação e vira comentário (`nit` não); item `[ ]` pré-merge desmarcado na descrição vira achado `major`
- [x] `author_only_in` no config: MR de um autor (ex.: bot) fora dos prefixos listados não entra na revisão automática; "Revisar agora" continua funcionando
- [x] Descrição desatualizada vira `nit` (só relatório); comenta só divergência que engana quem aprova/opera (comportamento novo para cliente/operação não descrito, promessa que o diff não cumpre)
- [x] Barra alta: descrição nunca comenta (divergência grave/checklist aberto só seguram pelo check `desc`); `minor` comenta e segura só com `post` (efeito concreto em produção); não repete ponto já levantado ou respondido
- [x] 👀 no MR enquanto revisa (sai no fim, inclusive em falha); espera até 10 min quem pôs 👀 nos últimos 15 min; antes de publicar relê as discussões e descarta achado com nota de qualquer autor no mesmo arquivo a ±10 linhas
- [x] Re-revisão incremental: commit novo depois de approve/changes revisa só o delta (comenta só nele); needs_human e "Revisar agora" revisam tudo; vindo de changes, só aprova com os meus comentários resolvidos
- [x] "Revisar agora" roda mesmo com o teto do dia atingido (o teto vale só para a fila automática); antes caía no "MR em draft" sem revisar

## PRCs (board de chamados com IA)

- [x] Protótipo: tela PRCs (Alt+8, depois de Bancos), coluna Análise (IA) com resultado completo (diagnóstico, contingência sem código, ACR), detalhe do card com a sessão do Claude, mover card muda o status no Jira
- [x] Ler o board pelo Jira (config em `~/.config/maestro/prc.json`, fora do repo)
  - Carga real medida em 2026-11-13: 25 cards, 8 colunas, ~13 s e US$ 0,012 (haiku, parse do `tool_result`). ACR pelo tipo de vínculo da config (`acr_link`): os humanos ligam nos dois sentidos.
- [x] Análise, contingência com aprovação e detalhe
- [x] Sem espelho do terminal: "Ir para a sessão" vai à aba e reabre a conversa (`--continue`) se fechada; pasta da sessão já confiável, sem a pergunta de trust que matava a sessão
- [ ] Conferir no uso real: arrastar um PRC novo abre o Claude direto, sem a pergunta de trust
  - Aprovação verificada em 2026-11-13 com `claude -p`: com os settings normais, `glab api -X POST` rodava direto (allow do usuário); a sessão isolada (`--setting-sources local`, cwd na pasta da sessão, MCPs por `--mcp-config`) pede aprovação para todo Bash e MCP, nega Edit/Write nos repos e as edições do ripwire, e libera leitura, Jira só leitura e o `result.json`. A pasta de repos tem `settings.local.json` com `Bash(git *)` e `Bash(python3 -)`: por isso o cwd não pode ser ela.
  - Teste no app com `claude` falso (ZDOTDIR põe o falso no PATH do pane): aba `PRC-1 · análise`, resultado no card, detalhe com passos e Yes/No com o agente bloqueado, `e` chegou ao pane, marca `exec` sobrevive a reabrir o app, edição em `prcs/` aparece na Atividade com desfazer.
  - Leitura sem pedir aprovação (2026-11-13, a pedido do Rafael: "incomoda e muito"): hook `prc-guard` libera Bash só de leitura (`git -C … log`, `cd … && git log`, `rg 'a|b' | head`), SELECT e schema do dbx; medido que `; touch`, redirecionamento para fora da sessão e escrita em repo continuam pedindo ou negados.
  - Não exercitado: clique em Yes/No e em Encerrar (o usuário estava usando a máquina; teclas mandadas direto à janela, sem foco). Desvio: o detalhe não mostra a descrição do card (o board não busca descrição; a IA lê o card na análise).
- [ ] Criar ACR e Nova feature a partir dela
  - [x] Nova feature (`n` ou botão no card com ACR ligada): diálogo de sempre, no repo culpado quando ele existe na pasta de repos, com a ACR, `fix/<ACR>-<causa>` e o pedido preenchidos; verificado no app de teste (busca no Jira ✓, modo plano marcado, cancelado sem criar worktree)
  - [ ] Primeira corrida real com o Rafael: análise, contingência e Criar ACR de ponta a ponta
- Desvio combinado: coluna com dois status ("com dev / fornecedor") usa o primeiro ao soltar; trocar por escolha se fizer falta

## Editor externo (troca o editor interno pelo editor de preferência)

- [x] Protótipo: "Abrir em ▾" no topo (`Ctrl+Shift+O`), Mudanças com nome primeiro e pasta nova numa linha, `↗` no arquivo e no bloco do diff, Problemas só com tarefas; sem abas de arquivo, Histórico, LSP e aba Arquivos
- [ ] Abrir no editor: detecção no `PATH`, preferido em `~/.config/maestro/editor.json`, worktree e `arquivo:linha` na janela da worktree
- [ ] Mudanças refeita: nome primeiro, pasta cortada pela esquerda, pasta não rastreada numa linha
- [ ] Remover editor interno, LSP, aba Arquivos e Histórico; README sem "Editor com LSP"
- Desvio: o artifact aprovado (GZF9CWBQ…) estava atrás do repo (sem PRCs); o protótipo desta rodada está publicado em claude.ai/artifact/N8zbGP664BMZGS6fxJCnDP

## Acesso remoto (celular)

- [x] Protótipo: "Celular: ligar acesso remoto" na paleta (apagado sem `ngrok`), diálogo do QR com Parear de novo e Desligar, "📱 remoto · 2 h 00" na barra de status; tela do celular (lista com fila, feature com pane, `1 Sim · 2 Sempre · 3 Não · ⏎ · Esc` e prompt, "Leia o QR no Maestro")
- [x] Servidor local (`127.0.0.1`) com token de uso único, cookie de sessão e expiração (2 h sem uso, 8 h no máximo)
- [x] Proxy para o herdr (`agent.list`, `agent.read`, `agent.send_keys`, `agent.prompt`) e página do celular
- [x] ngrok (`--inspect=false`, morto ao fechar), QR, indicador e README "Celular"
- [x] Celular mostra a conversa do transcript (balões, Markdown, ações recolhidas, cartão com as opções do menu); terminal só sob demanda
- [ ] Ponta a ponta com o celular no 4G
- Desvio: o "Ver como fica no celular" do diálogo é só do protótipo (demonstração); o app não tem.
- Extensão do protótipo: a tela do celular não existia; usa os mesmos tokens do `:root`. Publicado em claude.ai/artifact/N8zbGP664BMZGS6fxJCnDP

## Agentes: motor + Mergeável

- [x] Spike das permissões do `claude -p` (isolado, `dontAsk`, perfil do revisor, base de conhecimento)
- [x] Protótipo: modo Agentes (Precisa de você · Cuidando sozinho · detalhe), Fila, mascote, card do Mergeável na aba MR, pose na lista "Meus"
- [x] Identidade do Mergeável: `agents/mergeavel/agent.json`, `prompt.md`, retratos por pose
- [x] Motor `src/agents.rs`: `AgentDef`, trait `Kind`, estado, comando, execução, loop
- [x] Mergeável `src/mergeavel.rs`: instâncias, pendências, undraft, publicação, worktree, aviso de pronto; `mr_watch.rs` apagado
- [ ] Limpeza ignora worktrees de agentes vivos (depois do merge da limpeza de worktrees soltas)
- [x] UI: modo Agentes (`Alt+9`), Ver no terminal, mascote/Fila/aba MR/lista "Meus", vigia antigo fora do `shell.rs`
- [x] Verificação: clippy, testes, teste real na sessão `maestro-test`, prints com dados demo, PR com CI verde
- Canvas do desenho: claude.ai/artifact/XjuxJXY9UFNL8EFwTEUfwR
- Spike 1.1 (claude 2.1.347, `--restricted --tools … --settings --strict-mcp-config --permission-mode dontAsk`, `GITLAB_TOKEN=` `GLAB_CONFIG_DIR` vazio): editar, `npm test`, `git add` e `git commit` passam; `git push`, `glab api …/merge -X PUT`, `glab api … -f state_event=close` e `Write` fora da pasta são negados sem pergunta. `npm run evil` (script com `git push --force`) passou e criou a branch no remoto bare: furo de Bash aceito como risco, coberto por branch protection. Commit só casa com o allow como `git commit …` simples (sem `git -c … commit`): o prompt pede assim
- Spike 1.2: não precisou, o `--restricted` não barra o `git commit`
- Spike 1.3: `--resume <id>` com as mesmas flags continua a sessão (mesmo `session_id`, lembra a conversa) e o `result` do stream-json traz `session_id` e `total_cost_usd`
- Spike 1.4: perfil do revisor (`--setting-sources user --add-dir <outro> --settings` com hook `PreToolUse` + `--json-schema`): lê arquivo do outro repo, o hook nega o comando com `UPDATE`, a saída vem em `structured_output` no schema, skill do usuário sem shell embutido carrega (a `pipe`, que roda glab no carregamento, é negada pelo `dontAsk`)
- Spike 1.5: a base de conhecimento (conector do claude.ai) não aparece com `--strict-mcp-config`; sem ele, com `allow` só de `mcp__claude_ai_Base_Conhecimento__list_squads` e `dontAsk`, a chamada funciona. Vira `mcp_strict: false` no `agent.json`
- Retratos: `agents/mergeavel/poses/<pose>.svg` saem da prancheta "Mergeável · retrato" do canvas com os valores de cada pose; os PNG são `google-chrome --headless=new --default-background-color=00000000 --window-size=256,256 --screenshot=<pose>.png file://<pose>.svg`
- Desvio: o Mergeável roda sem MCP do Sonar (é plugin de um projeto só, fora do `~/.claude.json`); o Sonar chega pelo log do job em `.maestro/` e pela cobertura local
- Teste de ponta a ponta do motor (`cargo test e2e -- --ignored --test-threads=1`, glab e claude falsos, remoto `file://`): pipeline vermelho → commit do agente, push e resposta pelo Maestro; resposta na thread → esperando outros; verde → saiu do draft e revisão própria com `--resume`; pronto → um aviso só; pergunta → segura até a resposta, que entra no prompt; MR saiu → worktree removida
- Teste real na sessão `maestro-test` (app de verdade, glab e claude falsos, tudo isolado por env): os agentes rodam sozinhos na abertura sem nenhum pane; mascote com o retrato e "Agentes 1"/"Fila 1"; modo Agentes igual ao protótipo; resposta digitada → mesma sessão (`--resume`), commit publicado em `feat` e resposta postada na thread; "Ver no terminal" abriu o workspace e segurou o agente por duas voltas com pendência nova, e ao fechar ele rodou; Pausar segurou por duas voltas; no modo Agentes o mascote não aparece. O `claude` do terminal aberto é o real do zsh de login (parou na pergunta de confiança), como a memória avisa
- 8.3 conferida no código: o motor não usa `agent.prompt`; o único `pane.send_text` digita `claude --resume` no terminal que o "Ver no terminal" acabou de criar

## Agentes: Nitzsche (revisor)

- [x] Protótipo: Nitzsche no modo Agentes e veredito em "Para revisar", sem a aba "Revisão IA"
- [x] Identidade: `agents/nitzsche/agent.json` (perfil do revisor de hoje + base de conhecimento), `prompt.md`, retratos
- [x] Kind `src/nitzsche.rs`: elegíveis, itens por sha, publish pelo gate, Revisar agora e Pular
- [x] Modo MRs sem a aba IA; migração do `ai-review.json`
- [x] Verificação: clippy, testes, teste real na sessão `maestro-test`
- [x] PR com CI verde (#99)
- E2E (`cargo test e2e -- --ignored --test-threads=1`, glab e claude falsos, remoto `file://`): revisão → aprovação pelo gate; commit novo revisa só o delta (`git diff <sha>...HEAD`); gate segura → "Revise você" com o motivo e um aviso só, sem segurar o agente; Pular tira de "Precisa de você" até o próximo commit
- Teste real na sessão `maestro-test` (app de verdade, tudo isolado por env): `ai-review.json` virou memória e sumiu (o !8 aprovado apareceu "aprovou"); o !7 revisado sozinho na abertura, 👀 posto e tirado, mascote e Fila com o retrato do Nitzsche; modo Agentes como o protótipo (nome do agente em cada card, Revise você com "Abrir o MR", checklist Diff/Contexto/Comentários/Aprovação, Revisar agora e Pular); Pular → "pulado" e Fila 0; "Para revisar" com retrato e veredito, e o clique abre o detalhe; Revisar agora no aprovado → revisão inteira, "revisando" e botões apagados
- [x] Protótipo: barra "Pausar o Nitzsche" no topo do modo Agentes e "Ver relatório" no detalhe
- [x] Pausar o Nitzsche (grava só o `enabled`, sem reescrever o resto da config): pausado lê os MRs, não roda nem aprova, guarda a memória; "Revisar agora" roda mesmo assim; retomar não revisa de novo
- [x] Ver relatório: a gaveta "Revisão Claude" com o relatório salvo (checks, afirmações, achados → rascunhos na sha revisada)
- [x] Avisos de "pediu mudanças", "pedi para resolverem as threads" e "tirei minha aprovação"
- [x] "na fila" × "revisando" ao vivo em "Para revisar" (o modo Agentes manda os vereditos ao modo MRs)
- Teste real (2ª rodada, `maestro-test`): revisando ao vivo em Para revisar; pediu mudanças → comentário publicado e aviso; Ver relatório abriu a gaveta; Pausar → `enabled: false`, cards "pausado"; reiniciar pausado manteve a memória; Revisar agora rodou pausado; Retomar não revisou de novo
- Desvios: revisão que falha tenta de novo na volta seguinte e trava depois de 3 (antes esperava 1 h; vale também para o Mergeável, que antes tentava sem limite); até 3 revisões em paralelo, com o preparo da worktree em fila; o `daily_budget` da config deixou de valer (conta o teto do dia dos agentes); o `backfill` e o recheck de "confiança baixa" (estado antigo) saíram; entrada migrada de MR que não está na inbox na primeira volta se perde. O 👀 sai depois de toda execução; SQL negado pelo hook entra no histórico como "negado: …"

## Agentes: tela limpa

- [x] Protótipo: resumo no topo, "Seus MRs" e "MRs dos outros" separados, Nitzsche em lista compacta e revisões terminadas recolhidas (aprovado)
- [x] Resumo "Nada precisa de você" / "N precisam de você" com a contagem por agente
- [x] Seções por agente; Pausar o Nitzsche no cabeçalho de "MRs dos outros"
- [x] Lista compacta do Nitzsche (título sem "Draft:", etiqueta draft, repo !iid · autor, estado)
- [x] Pulados, aprovados e "você revisou" recolhidos em "Sem nada a fazer", com mostrar/esconder
- [x] Verificação: clippy, testes, teste no app (`maestro-test`, inbox de exemplo com 12 MRs: 7 pulados, aprovado, comentou, Revise você, revisando, esperando CI)
- [x] PR com CI verde (#100)
- Além do protótipo: estado "em draft", "CI vermelho" e "espera o CI" quando a revisão ainda não rodou (antes dizia "espera o autor"); sem a contagem do agente que tem zero MRs; o detalhe sem seleção cai no primeiro item visível

## Limpeza: worktrees soltas

- [x] Detecção: worktree solta em qualquer pasta dos repos de `repos_root()`, sem as de feature e as com pane aberto; registro sem pasta (`prune`); tamanho em disco
- [x] Diálogo: branch, tamanho, ordenação pelo maior e total no botão
- [x] Botão "Limpeza" na lateral sob "+ Nova feature"
- [x] Busca e exclusão em segundo plano: o clique não abre tela; estado no botão da lateral, toast no fim, clicar abre o resultado
- [x] Reconferir tudo antes de apagar (a lista pode ter ficado velha): o que mudou, foi aberto ou virou feature é pulado
- Extensão do protótipo: ele não tem a Limpeza; botão e diálogo usam os mesmos componentes (borda tracejada da "+ Nova feature", `.dlg`, `.btn`)
- [x] Verificação: app de teste num root descartável (busca, exclusão, foco, item que mudou é pulado)
- [ ] Verificação: leitura (sem apagar) nos repos reais pelo app

## Backlog (não entra sem decisão)

- Conflitos entre features (ripwire branch conflicts)
- Do merge à produção (rollout + Cloud Logging)
- Resumo de ausência
- Notificação no celular quando você está fora

## Agentes: custo por execução

- [x] Execução começa conversa nova; só retoma para responder à pergunta do agente
- [x] Mergeável busca também `origin/<target>` antes de rodar (sem `git fetch` negado)
- [x] Teste do resume
- [x] PR com CI verde (#101)

## Mergeável: editar a descrição do MR

- [x] `.maestro/description.md` com a descrição atual
- [x] Campo `description` no bloco; Maestro faz o PUT antes de responder/resolver threads
- [x] Prompt explica quando usar
- [x] e2e cobre o PUT antes da resposta (e deixa de esperar `--resume`)
- [x] PR com CI verde (#102)

## Nitzsche: repos fora da revisão

- [x] `skip_repos` no ai-review.json (repo exato ou grupo), com teste
- [x] README
- [x] canais-knowledge-book-tech no config local
- [x] PR com CI verde (#103)
## Mergeável: não travar em comando, hook ou ambiente

- [x] Comandos de leitura e git comuns liberados (sed, find, git grep/reset/rm…)
- [x] Prompt: um comando por chamada; hook por ambiente → valida e `--no-verify`; nunca `ask` por isso
- [x] Commits dos agentes sem `Co-Authored-By` (settings + prompt)
- [x] Testado com claude real: hook sem `DATABASE_URL` → commit com `--no-verify`, sem atribuição
- [x] PR com CI verde (#104)

## Menu de botão direito e reabrir sessão

Extensão do protótipo (não existe no aprovado): https://claude.ai/artifact/6iV8n6LCeKQa4ybFgjKiop

- [x] Menu de contexto (componente, faixa de abas, lateral)
- [x] Marca "em andamento" na aba (salva com as abas, paleta)
- [x] Índice de sessões incremental (leitura, refresh, disco, medição)
  - Medido em 16/12 nas sessões reais (só leitura, release): 187 arquivos, 97 reabríveis, 1,1 MB digitados · montar 0,85 s · atualizar sem mudança 2,5 ms · buscar em tudo 0,2 ms
- [x] Paleta "Reabrir sessão…" e reabrir (busca no que você escreveu, já aberta, env da feature)
- [x] cargo test, clippy, fmt
- [x] App de teste com prints (menu na aba e na lateral, Esc/setas, marca volta ao reiniciar e some ao fechar, busca por mensagem, PORT=4123 na feature reaberta, sessão já aberta só foca)
- [x] PR com CI verde (#105)

## Nitzsche: instruções por autor

- [x] `author_instructions` no ai-review.json, com teste
- [x] Texto no prompt do Nitzsche e da gaveta; marcador escrito no MR não expande
- [x] README
- [x] PR com CI verde (#108)

## Ritmo de MRs

Extensão do protótipo (não existe no aprovado): https://claude.ai/artifact/MZ1g32agi14L2ZdLipPaqG

- [x] Contagem por semana, mês e dia numa consulta só, com teste
- [x] Falha do GraphQL traz o motivo do glab e nunca vira zero
- [x] Faixa na aba Meus e meta em `MAESTRO_MR_GOAL`
- [x] README
- [x] App de teste com prints (abaixo da meta, meta batida, lista vazia, falha, janela estreita)
- [x] cargo test, clippy, fmt
- [x] PR com CI verde (#109)

## Execuções residuais na aba Agentes

- [x] Ao abrir, descarta instâncias de agentes que não existem mais, com teste
- [x] cargo test, clippy, fmt
- [x] PR com CI verde (#110)
