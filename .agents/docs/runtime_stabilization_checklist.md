# Runtime Stabilization Checklist (Bloqueio Pré-Merge `develop` -> `main`)

**Status:** PRONTO PARA VALIDAÇÃO MANUAL EM TTY (`9/9` itens implementados e `quality_gate.sh --full` aprovado)  
**Branch auditada:** `develop` (`b6e7455`..`c0c5860`, v0.21.0) vs `main`  
**Motivo do bloqueio:** Testes manuais em TTY real expuseram regressões de concorrência introduzidas na assincronização do event loop/histórico/respawn (`develop`), somadas a bugs de UI e dados obsoletos/fabricados herdados da `main` que a suíte hermética (`PromptHistory::open_in_memory()`, `FixtureReplayEngine`, chamadas síncronas em `App`) não cobria.

---

## Bloco A — Regressões Introduzidas no `develop` (Fases 2–5)

### 1. [CRÍTICA] `StreamEvent::Init` descartado por corrida no `tokio::select!`
- **Arquivos:** `src/infra/engine/opencode.rs:56-63`, `src/infra/engine/acp/mod.rs:109`, `src/ui/mod.rs:77-80, 178-251`, `src/infra/session/lifecycle.rs:182`, `src/ui/app/stream.rs:32-39`.
- **Causa raiz:** `SessionManager::spawn_engine_detached` roda em `bg_tasks` e envia `StreamEvent::Init` no canal `session_manager.tx` antes de `handle_bg_event` anexar o engine em `session_manager.sessions` e registrar `new_id` em `app.tabs`. Quando `session_manager.recv()` vence `bg_rx.recv()` no `tokio::select!`, o `Init` é descartado silenciosamente (~50% das vezes no OpenCode e em ACP rápido).
- **Correção objetiva:**
  - Garantir ordenação causal entre registro da sessão/aba e consumo de `StreamEvent`s do novo `SessionId`: ou pré-registrar o slot de sessão/aba antes de liberar eventos, ou encapsular um canal por spawn/bufferizar envelopes de `SessionId` pendente até `attach_engine` concluir, ou adiar a emissão de `Init` até após o attach.
- **Critério de aceite & teste real:**
  - Teste de integração exercitando `NewTab`, `CloseOrResetTab` e `RespawnSession` com `OpenCodeEngine`/engine que emite `Init` imediatamente antes do envio do `BgEvent`, provando em 100/100 iterações que `status != Initializing`, `conversation_id`, `served_model` e `context_window_hint` são aplicados na aba.

### 2. [ALTA] `/resume` abre vazio/defasado e `history.subscribe()` não tem consumidor na UI
- **Arquivos:** `src/infra/history/mod.rs:167-203`, `src/infra/history/worker.rs:43-44, 88-102`, `src/infra/history/sessions.rs:57-144, 179-225, 295-321`, `src/ui/app/commands/resume.rs:138-145, 239-243`, `src/ui/mod.rs`.
- **Causa raiz:**
  1. `snapshot_tx` inicia vazio e o worker só publica sessões locais **após** finalizar a varredura dos bancos externos (`agent.db` / `opencode.db`).
  2. Mutações em disco (`record_session`, `rename_session_with_source`, `delete_session`) não refletem imediatamente no snapshot até o worker drenar a fila.
  3. Nenhum braço de `src/ui/mod.rs` assina `app.history.subscribe()`, então um modal `/resume` aberto nunca recebe atualização quando o snapshot muda.
- **Correção objetiva:**
  - Publicar as sessões locais do SQLite imediatamente no boot do worker **antes** de varrer bancos externos (em seguida publicar o snapshot enriquecido).
  - Inscrever `history_rx = app.history.subscribe()` no `tokio::select!` de `src/ui/mod.rs` para atualizar o modal `/resume` aberto (preservando filtro/seleção) e marcar `app.dirty = true` sempre que chegar novo snapshot.
  - Garantir consistência imediata após `/rename` e deleção de sessão no modal aberto.
- **Critério de aceite & teste real:**
  - Teste com `PromptHistory::open(...)` em SQLite real em diretório temporário (`tempfile`), verificando que: (a) sessões locais aparecem antes da varredura externa; (b) `history.subscribe()` atualiza um modal `/resume` já aberto sem precisar fechar/reabrir; (c) `/rename` e delete refletem imediatamente na reabertura.

### 3. [ALTA] Troca de aba durante respawn/reset assíncrono dessincroniza `active_session_id`, modais e metadados
- **Arquivos:** `src/ui/app/respawn.rs:324-328, 433-434`, `src/ui/app/tabs.rs:298`.
- **Causa raiz:**
  - `self.session_manager.set_active_session(new_id)` e `self.modals.remove_danger_modal()` são executados incondicionalmente ao concluir respawn/reset, mesmo quando `tab_idx != self.active_tab_index`.
  - `apply_hydrated_session` lê `self.active_mode_name()` e `self.active_model_name()` da aba ativa em vez da aba `tab_idx`.
- **Correção objetiva:**
  - Só chamar `set_active_session` e `remove_danger_modal` quando `tab_idx == self.active_tab_index`.
  - Ler `mode` e `model` a partir do `SessionId` / metadata da aba alvo (`tab_idx`).
- **Critério de aceite & teste real:**
  - Teste multi-aba disparando respawn na aba 0, trocando para aba 1 (com `DangerConfirmation` aberto) antes da chegada de `RespawnFinished`, validando que `active_session_id` continua na aba 1, o modal da aba 1 permanece intacto e `TurnMeta` da aba 0 recebe modo/modelo da aba 0.

### 4. [ALTA] `CloseOrResetTab` em aba única injeta `SessionId` dummy não registrado (`ProcessNotRunning`)
- **Arquivos:** `src/ui/app/tabs.rs:191-206, 231-236`, `src/ui/mod.rs:88-115`.
- **Causa raiz:** `prepare_single_tab_reset` substitui `tabs[0]` por `TabState::new(SessionId::new(), ...)` sem registrar o ID em `sessions` nem em `dormant_metadata`, enquanto `detach_and_shutdown_background` zera `active_session_id`. Enviar prompt durante `"Starting session..."` cai em `dispatch_prompt_sync` e falha com `"Process not running"`.
- **Correção objetiva:**
  - Marcar explicitamente a aba em estado de reset/spawn pendente (ou enfileirar prompts submetidos durante o reset para envio automático ao concluir `finish_tab_reset`), evitando despacho para `SessionId` inexistente e preservando metadados de config para `/model` e `/mode`.
- **Critério de aceite & teste real:**
  - Teste submetendo prompt e abrindo `/model`/`/mode` durante a janela entre `prepare_single_tab_reset` e `finish_tab_reset`, garantindo ausência de `ProcessNotRunning` e despacho correto após o spawn concluir.

### 5. [ALTA] Prompt submetido durante `RespawnSession` em voo vai para sessão antiga (e é perdido) ou corre `session/load` concorrente
- **Arquivos:** `src/ui/mod.rs:88-115, 213-237`, `src/ui/app/respawn.rs:161-183`.
- **Causa raiz:**
  - Quando `shares_active_conv == false` (`/resume` ou troca de backend), `old_id` continua ativo até `RespawnFinished`: o prompt vai para o backend antigo e é apagado quando `apply_respawn_outcome` troca `tab.cache`.
  - Quando `shares_active_conv == true` (`/model` ou `/mode` em conversa ativa), `old_id` fica dormente durante o shutdown de `old_handle` e um novo prompt dispara um segundo `run_respawn_io` concorrente para o mesmo `conversation_id`.
- **Correção objetiva:**
  - Rastrear estado `respawn_in_flight` por aba (vinculado ao `OpToken` ativo): enquanto houver respawn em voo nessa aba, enfileirar o prompt em `tab.queued_prompts` (sem despachar para o engine antigo nem disparar segundo respawn) e drenar automaticamente quando `RespawnFinished` concluir.
- **Critério de aceite & teste real:**
  - Teste cobrindo ambos os caminhos (`shares_active_conv == false` e `true`) com submissão de prompt antes de `RespawnFinished`, comprovando que o prompt não é perdido, nenhum segundo respawn concorrente é iniciado e o prompt é enviado na nova sessão após conclusão.

### 6. [MÉDIA] Retomada de sessão dormente limpa `queued_prompts` e `/model` adia persistência de `config.toml`
- **Arquivos:** `src/ui/app/respawn.rs:306-327`, `src/ui/app/commands/modals.rs:50-71`, `src/ui/tab.rs:210-218`.
- **Causa raiz:**
  - `apply_respawn_outcome` chama `transition_turn(TurnEvent::RespawnReset)`, que executa `self.queued_prompts.clear()`, apagando follow-ups digitados enquanto `"Resuming session..."` estava em voo.
  - `ModalAction::SelectModelEffort` atualiza `self.user_config` em memória, mas só persiste em disco dentro de `apply_respawn_outcome`; se o respawn falhar ou for superado, memória e `config.toml` divergem.
- **Correção objetiva:**
  - Preservar `queued_prompts` quando o respawn for retomada dormente (ou `respawn_in_flight` da mesma conversa), limpando apenas quando for troca explícita de sessão (`/resume` para outra conversa ou `/clear`).
  - Persistir `UserConfig` via tarefa assíncrona dedicada (`config_store::save`) imediatamente ao confirmar `/model` (ou só mutar `self.user_config` em memória quando o respawn confirmar).
- **Critério de aceite & teste real:**
  - Testes validando preservação de `queued_prompts` na retomada dormente e consistência entre `self.user_config` e `config.toml` mesmo em erro de respawn.

---

## Bloco B — Bugs de UI e Dados Obsoletos/Fabricados (Presentes em `main` e `develop`)

### 7. [ALTA] Cursor físico do terminal piscando sobre os modais
- **Arquivos:** `src/ui/app/render/mod.rs:139-149`, `src/ui/app/render/welcome.rs:194-196`.
- **Causa raiz:** `frame.set_cursor_position((cursor_x, cursor_y))` é chamado para o input mesmo quando `!self.modals.is_empty()`. Como os modais renderizam sobre a tela (e na welcome screen o input está centralizado atrás do modal) sem sobrescrever o cursor, o `ratatui` emite `show_cursor()` sobre o modal.
- **Correção objetiva:**
  - Só chamar `frame.set_cursor_position(...)` no input principal quando `self.modals.is_empty()` (e, se algum modal com campo de busca precisar de cursor explícito no futuro, posicioná-lo exclusivamente dentro do próprio modal).
- **Critério de aceite & teste real:**
  - Teste de renderização com `TestBackend` abrindo `/model`, `/quota`, `/resume` e paleta de comandos tanto na welcome screen quanto em chat ativo, verificando que o cursor não é posicionado na área do input por baixo do modal.

### 8. [ALTA] `/model` exibindo lista desatualizada, timeout curto sem retry e modal sem refresh ao vivo
- **Arquivos:** `src/infra/transport/mod.rs:127-171`, `src/ui/app/mod.rs:284-290`, `src/ui/mod.rs:68-70`, `src/ui/modal/model_effort/providers.rs:201`.
- **Causa raiz:**
  1. `EngineConfig::default_fallback_models()` contém apenas 9 entradas obsoletas, enquanto `agy models` real retorna 26 entradas (`gemini-4-neon`, `gemini-4-carbon`, `gemini-4-hydrogen`, `gemini-pro-orchestrator*`, variantes `low`/`medium` de Claude).
  2. `App::set_backend_models` grava em `self.backend_models`, mas não propaga para um `Modal::ModelEffort` já aberto (embora `ModelEffortModal::set_backend_models` já exista) e não marca `self.dirty = true`.
  3. Timeout de `3s` em `fetch_available_models` é apertado (`agy models` leva `~1.6s` warm) e fixa o fallback permanentemente sem retry ao reabrir `/model`.
- **Correção objetiva:**
  - Em `App::set_backend_models`, propagar imediatamente para `Modal::ModelEffort` se aberto e marcar `self.dirty = true`.
  - Aumentar timeout de descoberta (`>= 8s`), sinalizar estado de carregamento/erro real quando a descoberta ainda não retornou ou falhou, e permitir nova tentativa ao abrir `/model` se a descoberta anterior falhou (em vez de congelar lista fallback obsoleta).
  - Atualizar ou eliminar lista fallback estática desatualizada, garantindo paridade com a saída real de `agy models` e `opencode models`.
- **Critério de aceite & teste real:**
  - Teste validando atualização ao vivo de `Modal::ModelEffort` aberto ao receber `backend_models_rx` + marcação `dirty = true`, e teste de parser contra captura real de `agy models` (26 modelos) e `opencode models`.

### 9. [CRÍTICA] `/quota` descarta cota real do `agy` (`groups.len() < 3`) e renderiza grupos/100% fabricados
- **Arquivos:** `src/infra/usage/cli.rs:108, 123-130`, `src/infra/usage/fetch.rs:10-63`, `src/core/usage/parse.rs:77, 90, 211-288, 348-374`, `src/core/usage/mod.rs:108-167`, `src/ui/modal/usage/mod.rs:111-115`.
- **Causa raiz:**
  1. `agy -p "/usage" --output-format json` real retorna agora **2 grupos** (`Gemini Models` unificado e `Claude and GPT models`), levando `~3.1s`. `cli.rs:124` rejeita qualquer resposta com `groups.len() < 3`, descartando 100% das respostas reais do CLI.
  2. Ao cair no fallback HTTP, `parse_available_models` e `merge_quota_groups` injetam 3 slots hardcoded obsoletos (incluindo `GEMINI 4 ARGON` separado com `100%` / `"Quota available (Weekly)"` e descrição antiga `"Gemini Flash, Gemini Pro"`).
  3. `UsageSummary::offline_summary()` fabrica `"Google AI Pro"` com 3 grupos em `100%` em vez de exibir estado indisponível/offline.
  4. Timeout do CLI em `cli.rs:108` está em `5s` (margem pequena sobre `3.1s` reais).
- **Correção objetiva:**
  - Aceitar qualquer resposta válida com `!groups.is_empty()` em `src/infra/usage/cli.rs` (removendo a trava `groups.len() < 3`) e elevar timeout do CLI para `>= 10s`.
  - Remover injeção de grupos hardcoded obsoletos (`GEMINI 4 ARGON`, descrições estáticas e buckets sintéticos `100%`) em `src/core/usage/parse.rs`: renderizar apenas os grupos efetivamente retornados pelo CLI/API.
  - Remover `offline_summary()` com dados falsos de `100%` / `"Google AI Pro"`: quando offline ou com falha de coleta, exibir mensagem explícita de indisponibilidade/erro no `UsageModal`, nunca números fabricados.
- **Critério de aceite & teste real:**
  - Teste unitário/integração parseando payload real de 2 grupos do `agy -p "/usage" --output-format json` garantindo que os percentuais reais (ex.: 56% / 49% / 100%) e exatamente 2 grupos são exibidos sem fallback HTTP.
  - Teste confirmando que falha/modo offline exibe erro/estado indisponível e **nunca** renderiza `100%` fabricado ou grupo `GEMINI 4 ARGON` inexistente.

---

## Gate Obrigatório Antes de Liberar Merge `develop` -> `main`

1. [x] Todos os 9 itens acima implementados e cobertos por testes automatizados direcionados (incluindo SQLite real em `tempfile` e corridas do `tokio::select!`).
2. [x] `.agents/skills/frontal-quality-gate/scripts/quality_gate.sh --full` aprovado sem `ATOMIC_OVERRIDE` (21 unitários + 339 integração).
3. [ ] **Validação manual interativa em TTY real** (`cargo run --release`) cobrindo:
   - Boot em `agy` e `opencode`, `Ctrl+T` (nova aba), `Ctrl+W` (reset de aba única) e envio imediato de prompt.
   - `/model` exibindo os modelos reais atualizados de `agy` e `opencode`, com persistência em `~/.frontal/config.toml`.
   - `/quota` exibindo os grupos e percentuais reais de `agy` (sem `GEMINI 4 ARGON` / `100%` fabricado) e `opencode`.
   - `/resume` listando sessões reais imediatamente ao abrir, `/rename` e deleção refletindo na hora.
   - Troca de abas durante respawn/streaming e modais abertos **sem cursor piscando**.
