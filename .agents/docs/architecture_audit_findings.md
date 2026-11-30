# Frontal Architecture Audit Findings & Follow-Up Tracker (Parte 2)

**Documento complementar de:** [`architecture_roadmap.md`](./architecture_roadmap.md) e [`ARCHITECTURE.md`](../../ARCHITECTURE.md)  
**Última atualização:** Fase 5 concluída (helper SQLite read-only unificado em `src/infra/history/sqlite.rs`, particionamento de `process/{mod.rs,reaper.rs}` e `boundary_matchers.rs`, fluxo paralelo `git worktree`, CI em `main`/`develop` e cadência de auditoria a cada 10 bumps em `card_lifecycle.sh`; `quality_gate.sh --full` aprovado).  
**Finalidade:** Registrar apontamentos abertos, débitos parciais e riscos verificados por fase para impedir que itens críticos sejam esquecidos ao avançar para as próximas etapas.

---

## 1. Painel de Notas por Fase

| Escopo | Nota | Estado | Resumo Objetivo |
| :--- | :---: | :--- | :--- |
| **Fase 0** (Blindagem & Scale Baseline) | **9.8 / 10** | Concluída na Fase 4 | `boundaries.rs` zerou `LEGACY_ALLOWLIST` (0 entradas) e `scale_baseline.rs` valida trabalho real de parse incremental/coalescido, prefix-sum $O(\log B)$, cache do editor e tetos de retenção. |
| **Fase 1** (Ciclo de Vida & Estado Único) | **9.8 / 10** | Concluída | `ProcessGroupGuard` migrado para thread OS reaper dedicada (`process/reaper.rs`), `#[cfg(not(unix))]` em `usage/cli.rs`, `self.sessions`/`deleted_ids` e abertura síncrona removidos de `PromptHistory`, `TabState::turn_started_at()` lê diretamente de `TurnState`, e aberturas SQLite read-only consolidadas em `src/infra/history/sqlite.rs`. |
| **Fase 2** (Event Loop & Separação de Camadas) | **9.6 / 10** | Concluída | Event loop 100% não bloqueante, `OpToken` em respawns/clipboard, limpeza de `dormant_metadata`, remoção de `Mutex` na UI e no `interrupt`, teardown de `pgid_guard` validado por `pgid` antes de zerar `active_pgid`, startup/histórico sem bloqueio e docs/wiki sincronizados. |
| **Fase 3** (Contrato Único Multi-Backend) | **9.3 / 10** | Concluída | `BackendDescriptor`/`ModelIdFormat`/`SessionKey` em `src/core/backend.rs`, `BackendAdapter`/`BackendRegistry` unificando spawn, descoberta de modelos, catálogo, histórico externo, deleção isolada por storage e uso/stats; `App::backend_models` e `UsageService` parametrizados por `BackendKind`; migração SQLite v2 com cobertura `0->2`, `1->2` e idempotência; `LEGACY_ALLOWLIST` zerada (0 entradas); `CommandRegistry` unificado com `allows_args`; limpeza de estados mortos em `ModelEffortModal` e remoção de `is_opencode` em `UsageModal`. |
| **Fase 4** (Otimização 60 FPS & Memória) | **9.6 / 10** | Concluída | Streaming Markdown incremental com congelamento de prefixos seguros (`src/ui/cache/streaming.rs`), `has_unconsolidated_blocks()` $O(1)$, prefix-sum `cumulative_lines` $O(\log B)$, extração clipboard via `LineExtractMeta` L1 sem reverse-parse, alinhamento de rodapé/spinner em `panes.rs`/`mouse.rs`, cache de layout `(revision, width)` e `Arc<HashMap<PasteId, Arc<str>>>` no `PromptEditor`, eviction de `l2_cache`/`code_highlighters`/`suspended_events`, SHA-256 + cota LRU e encoder PNG DEFLATE comprimido em Rust puro. |
| **Fase 5** (Consolidação 10/10 & `git worktree`) | **9.8 / 10** | Concluída | `ARCHITECTURE.md` consolidado; helper único `src/infra/history/sqlite.rs` cobrindo os 10 pontos read-only; `process/{mod.rs,reaper.rs}` (279L / 241L) e `boundaries.rs` + `boundary_matchers.rs` (210L / 292L) com folga operacional `>= 200` linhas; `.wiki/` resolvido via `--git-common-dir` em `quality_gate.sh`, `wiki_sync.sh`, `bootstrap.sh` e `card_lifecycle.sh`; `.agents/scripts/worktree.sh`, CI em `main`/`develop` com `concurrency` e cadência de auditoria a cada 10 bumps em `card_lifecycle.sh`. |
| **Média das Entregas (Fases 0–5)** | **9.8 / 10** | — | Arquitetura geral evoluiu de **5.5/10** -> **7.0/10** -> **9.4/10** -> **9.6/10** -> **9.8/10** (Fases 0–5 concluídas; 0 `CRITICAL`/`HIGH`, 0 residuais abertos). |

---

## 2. Apontamentos — Fase 0

- [x] **Cobertura adicional em `tests/domains/architecture/boundaries.rs` + `boundary_matchers.rs`** *(resolvida na Fase 2; matchers extraídos na Fase 5)*:
  - `has_static_mutex_or_rwlock` (`boundary_matchers.rs`) agora resolve aliases `type` e `use ... as ...` transitivos (`collect_lock_type_aliases`).
  - `scan_core_violations` (`boundaries.rs`) bloqueia `CoreHardcodedStoragePath` (`opencode.db`, `history.db`, `conversation_summaries.db`, `antigravity-oauth-token`, `transcript.jsonl`).
  - `scan_ui_violations` (`boundaries.rs`) bloqueia todos os paths de storage acima e `UiWildcardInfraReexport` (`pub use crate::infra::...*`).
  - `LEGACY_ALLOWLIST` zerada (**0 entradas** — última entrada em `src/ui/app/respawn.rs` eliminada na Fase 3) e regras ampliadas (`UiBackendKindVariantBranch` cobrindo variantes, `BackendKind::parse(...)` e imports agrupados/wildcard, `CoreSesPrefixHeuristic`, `InfraSesPrefixOutsideBackends` e `strip_cfg_test_items` por profundidade de chaves).
- [x] **Métricas reais de trabalho em `tests/domains/cache_and_markdown/scale_baseline.rs`** *(resolvida na Fase 4)*:
  - Adicionados `test_scale_baseline_coalesced_and_incremental_markdown_parse`, `test_scale_baseline_prefix_sum_lookup_and_memory_retention_bounds` e `test_scale_baseline_highlighter_cap_and_reference_link_consolidation` validando complexidade linear de bytes parseados ($O(M)$), burst coalescido (`<= 2` parses), tuplas exatas `(block_idx, local_line)` e equivalência de `visible_slice` via `block_index_at_line`, retenção exclusiva da largura ativa no `l2_cache`, teto `512` e eviction imediata de `code_highlighters` na consolidação, resolução de reference links cruzando fronteira de congelamento, zero recomputação de layout do `PromptEditor` em repouso e teto `MAX_SUSPENDED_EVENTS` (`512`).

---

## 3. Histórico & Residuais — Fase 1

### 3.1 Máquina de Estados `TurnState` (`src/ui/tab.rs`)
- [x] Eliminar `waiting_for_response` paralelo e derivar `is_waiting_for_response()` de `TurnState::Submitting`.
- [x] Fechar desvios de `transition_turn` em `stream.rs`, `clear_active_tab`, `close_or_reset_tab` e `cli.rs`, além de tratar `TurnState::Interrupting` em `StreamActivity` e limpar `in_flight_usage` em `TurnCompleted`.
- [x] `TurnState::Streaming { started_at }` (`src/ui/tab.rs:123-126`) lido diretamente por `TabState::turn_started_at(&self)` (sem campo paralelo `turn_started_at`).

### 3.2 Centralização SQLite & Split-Brain de Histórico (`src/infra/history/`)
- [x] Remover `agent_cache: Arc<RwLock<Vec<SessionRecord>>>` da UI (`PromptHistory`), mover para o worker e conectar `HistorySnapshot` (`sessions` + `agent_sessions`) em `resume.rs`, `respawn.rs` e `sessions.rs`.
- [x] Aplicar `PRAGMA synchronous = NORMAL;` no `bg_conn` (`worker.rs`), unificar precedência de títulos (`>=` via `TitleSource::can_override`) e checar `cid` normalizado em `sync.rs`.
- [x] Eliminar `self.sessions` / `self.deleted_ids` (`publish_local_snapshot`) do lado da UI em `PromptHistory` (`src/infra/history/mod.rs:136-148`, isolando `InMemoryStore` só em `open_in_memory`), mover abertura/migração SQLite de `open_with_external_dbs` para `spawn_history_worker` (`worker.rs:21-102`), conectar hidratação de respawn via `HydrationClient` (`&bg_conn`) e remover `pub use crate::infra::history::*;` de `src/ui/history.rs:4`.
- [x] *(Concluído na Fase 5)* Consolidar aberturas SQLite read-only ad-hoc restantes em `src/infra/history/` (`hydrate.rs`, `messages.rs`, `telemetry.rs`, `agent.rs` e `opencode/mod.rs`) atrás de `src/infra/history/sqlite.rs`.

### 3.3 `ProcessGroupGuard`, `SessionConfig`, `reconfigure` e Docs
- [x] Eliminar todas as chamadas diretas a `libc::killpg` fora de `src/infra/engine/process.rs` e sinalizar `SIGTERM` na saída natural de `opencode.rs` e `clipboard/platform.rs`.
- [x] Corrigir `AcpEngine::reconfigure` (`shutting_down = true` apenas após `Self::spawn` bem-sucedido).
- [x] Eliminar duplicação dos 11 campos entre `SessionConfig` e `EngineConfig` (`SessionConfig(pub EngineConfig)`), usar `default_history_path()` em `App::new` e sincronizar `AGENTS.md` e `README.md`.
- [x] Endurecer `ProcessGroupGuard::drop` (`src/infra/engine/process.rs:304`) com thread OS dedicada `"frontal-pgid-reaper"` + `BinaryHeap` de deadlines (independente do runtime Tokio, com fallback imediato para `SIGKILL` só se falhar envio/spawn) e adicionar `#[cfg(not(unix))]` kill explícito no timeout de `src/infra/usage/cli.rs:24-83`.
- [x] *(Corrigido no fechamento da Fase 2)* Atualizar `.agents/docs/structure.md` e `.wiki/Frontal-Architecture.md` (ver item 4.4).

---

## 4. Apontamentos — Fase 2 (Concluída)

### 4.1 O Que Já Está Entregue na Fase 2
- [x] `UserConfig` (`src/core/config.rs`), `ModelCatalog` (`src/core/model_catalog.rs`) e `SessionId::new()` (`src/core/protocol/mod.rs`) puros sem I/O (`std::fs` e `rusqlite` extraídos para `src/infra/config_store.rs` e `src/infra/model_catalog.rs`).
- [x] `UsageService` instanciado em `src/infra/usage/` (`mod.rs`, `cli.rs`, `fetch.rs`, `opencode_api.rs`, `stats.rs`) + tipos/parsers puros em `src/core/usage/`, removendo `USAGE_CACHE`, `OPENCODE_USAGE_CACHE`, `OPENCODE_STATS_CACHE` e todo I/O/subprocesso/SQLite de `src/ui/modal/usage/`.
- [x] `FileSearchIndex` (`src/infra/fs_search.rs`) migrado de `RwLock` para `tokio::sync::watch::Receiver`.
- [x] Todos os 9 braços do `tokio::select!` (`src/ui/mod.rs:67-299`) livres de `.await` inline para `spawn`, `shutdown`, `respawn`, `hydrate`, `send_prompt`, `CopyClipboard` (`arboard` via `spawn_blocking`) e `PasteClipboard`; `AcpEngine::send_prompt` + `prep_worker` (`src/infra/engine/acp/coordinator.rs:313-420`) executando leitura de mídia e Base64 em `spawn_blocking` com `cancel_gen`.

### 4.2 Bugs de Concorrência & Cancelamento (`OpToken`) — Corrigidos
- [x] **Corrigir descarte obsoleto de `RespawnFinished` em `src/ui/mod.rs` (`handle_bg_event`):**
  - `apply_respawn_outcome` (`src/ui/app/respawn.rs`) agora retorna `Result<Option<SessionId>, EngineError>` (`Ok(None)` para descarte por mismatch de `OpToken`), e `handle_bg_event` valida `(tab_id, generation_id)` tanto em `Ok(Some(_))` quanto em `Err(_)`, ignorando silenciosamente `Ok(None)`.
- [x] **Corrigir vazamento de `dormant_metadata` em `src/ui/app/respawn.rs`:**
  - No caminho de descarte de `apply_respawn_outcome`, quando `plan.shares_active_conv` é `true` e nenhuma aba referencia `plan.old_id`, `session_manager.remove_dormant_metadata(&plan.old_id)` é executado (coberto por teste unitário em `src/ui/app/respawn_tests.rs`).
- [x] **Proteger `PasteClipboard` / `InspectPastedText` com `OpToken` (`src/ui/mod.rs`, `src/ui/app/events/mod.rs`):**
  - Canal `paste_tx`/`paste_rx` e `App::apply_paste_outcome` agora carregam e validam `OpToken { tab_id, generation_id }` via `App::active_op_token()`.

### 4.3 Bloqueios e Locks Síncronos Residuais na UI / Startup — Corrigidos
- [x] **Remover `stdout().lock().flush()` síncrono ad-hoc do loop da UI:**
  - Notificações sensoriais (`src/ui/app/stream.rs` -> `notify::sensory_notification_bytes`) e sequências OSC 52 (`src/ui/mod.rs` -> `take_pending_osc52_bytes`) agora são enfileiradas em `App::pending_terminal_writes` e descarregadas de forma sincronizada com `Terminal::draw` via `TerminalGuard::write_raw_sequences` (`src/ui/terminal.rs`).
- [x] **Remover `std::sync::Mutex` síncrono de `UsageModal` e `OpenCodeEngine::interrupt`:**
  - `UsageModal` (`src/ui/modal/usage/mod.rs`, `render.rs`) migrado para estado UI-owned com `RefCell<UsageState>` / `RefCell<StatsState>` e `RefCell<Option<Receiver<...>>>` alimentado por `mpsc::try_recv`, sem `Arc`/`std::sync::Mutex`.
  - `OpenCodeEngine::interrupt` (`src/infra/engine/opencode.rs`) migrado para leitura atômica de `active_pgid` + `process::signal_pgid` (`src/infra/engine/process.rs`), sem adquirir `pgid_guard.lock()`.
- [x] **Eliminar I/O / bloqueio síncrono restante em startup e `Up` do histórico:**
  - `cli::run_from_env` carrega `config_store::load()` uma única vez via `tokio::task::spawn_blocking` e injeta o `UserConfig` em `EngineConfig::from_user_config` e `App::new_with_config`.
  - `PromptHistory::ensure_entries_loaded` (`src/infra/history/mod.rs`) removeu o fallback bloqueante `done_rx.recv_timeout(2000ms)` em `KeyCode::Up`, consultando apenas `entries_rx.borrow()` de forma não bloqueante.

### 4.4 Higiene de Commits e Paridade Documental — Concluída
- [x] **Fatiar os commits da Fase 2 respeitando o limite atômico:**
  - Entregas da Fase 2 fatiadas em commits lógicos (`6ba9be5`..`9fc79a0`) e ajustes de fechamento prontos para auditoria/commit.
- [x] **Sincronizar documentação com os módulos reais da Fase 2:**
  - [`.agents/docs/structure.md`](./structure.md), [`.wiki/Frontal-Architecture.md`](../../.wiki/Frontal-Architecture.md) e [`.agents/docs/architecture_roadmap.md`](./architecture_roadmap.md) atualizados com os módulos e responsabilidades reais da Fase 2.

---

## 5. Apontamentos — Fase 3 & Fase 4 (Concluídas)

- **Fase 3 (`BackendAdapter`) — Concluída:**
  - `UsageModal::load_for_backend` respeita `allow_network = false` em backends com stats; `handle_delete_session` consulta o `backend` salvo antes do `DELETE` e filtra deleções externas via `SessionKey` + `BackendRegistry::should_delete_external_session`.
  - Descoberta de modelos e catálogo unificados em `BackendRegistry::{spawn_model_discovery, load_combined_model_catalog}` com `App::backend_models: BTreeMap<BackendKind, Vec<(String, String)>>` e canal único `backend_models_rx`.
  - Histórico externo (`ExternalStoragePaths`), `UsageService` (`HashMap<BackendKind, ...>`), `UsageModal` (rótulos via `BackendDescriptor`), `FrontalEngine` (métodos centralizados) e `BackendRegistry` desacoplados de ramificações binárias.
  - `ModelEffortModal::back_to_providers` preserva o provedor secundário selecionado; `CommandRegistry` centraliza `allows_args`; `prepare_respawn` consulta `sessions` + `agent_sessions`.
  - Cobertura de migrações ampliada (`0 -> 2`, `1 -> 2` com `NULL`/vazio -> `'agy'` e idempotência ao reabrir `v2`).
- **Fase 4 (Otimização 60 FPS & Memória Limitada) — Concluída e Endurecida:**
  - `src/ui/cache/streaming.rs` congela segmentos Markdown completos anteriores a `\n\n` seguro fora de code fences em L1 (guardando também listas delimitadas por `\t`), re-parseia `block.content` inteiro na consolidação quando há definições de referência (`]:`) para preservar reference links, e `has_unconsolidated_blocks()` usa `unconsolidated_count` em $O(1)$.
  - `RenderCache` mantém `cumulative_lines` para `total_lines()` $O(1)$ e `block_index_at_line`/`visible_slice`/`toggle_collapsible_at_line` $O(\log B)$, além de `LineExtractMeta` em `CachedBlockLines` eliminando reverse-parse de prefixos visuais em `src/ui/cache/slice.rs`.
  - `src/ui/app/render/panes.rs` e `src/ui/app/events/mouse.rs` alinham linhas sintéticas de rodapé/spinner com o espaço de coordenadas do viewport e limitam hit-test/seleção a `cache.total_lines()`.
  - `PromptEditor` cacheia layout/texto por `(rope_revision, width)` via `RefCell` e compartilha `paste_registry` em `Arc<HashMap<PasteId, Arc<str>>>` nos snapshots de undo.
  - `l2_cache` retém apenas a largura ativa, `code_highlighters` e `frozen_lines` são liberados imediatamente em `consolidate_active_turn_with_meta` (teto de `512` checkpoints por highlighter durante streaming) e `TabState::suspended_events` usa `VecDeque::pop_front` com teto `MAX_SUSPENDED_EVENTS` (`512`).
  - `src/infra/clipboard/media_cache.rs` substitui CRC32 por SHA-256 em Rust puro com renovação de `mtime` em cache hit (LRU real, cota `128 MiB` / `256` arquivos) e limpeza de `.tmp_*.part` em falhas de escrita; `src/infra/clipboard/deflate.rs` isola o encoder PNG DEFLATE Fixed-Huffman LZ77 (mantendo `image_codec.rs` em 284 linhas) com testes de 1x1, payload incompressível, distâncias > 32 KiB e SHA-256 multi-bloco (56 bytes).
  - `.wiki/Frontal-Architecture.md` sincronizada e commitada no espelho `.wiki/`.

---

## 6. Escopo Entregue — Fase 5 (Consolidação 10/10 & `git worktree`)

- [x] **Contrato arquitetural canônico (`ARCHITECTURE.md`):** criado na raiz com regras de camada, invariantes e ADRs 001–006, sincronizado com `AGENTS.md`, `README.md`, `.wiki/Frontal-Architecture.md`, `.agents/docs/multi_harness_architecture.md` e `.agents/skills/frontal-card-lifecycle/SKILL.md`.
- [x] **Consolidar aberturas SQLite read-only em `src/infra/history/`:** `src/infra/history/sqlite.rs` (`open_readonly` / `open_readonly_with_timeout` com `path.is_file()`, `SQLITE_OPEN_READ_ONLY` e `busy_timeout`) substituindo os 10 pontos ad-hoc em `hydrate.rs`, `messages.rs`, `telemetry.rs`, `agent.rs` e `opencode/mod.rs`.
- [x] **Abrir margem de linhas em arquivos no teto (`<= 500`):** `src/infra/engine/process.rs` (499L) particionado em `src/infra/engine/process/{mod.rs,reaper.rs}` e `tests/domains/architecture/boundaries.rs` (498L) particionado em `boundaries.rs` + `boundary_matchers.rs`.
- [x] **Habilitar fluxo de desenvolvimento paralelo via `git worktree` e CI em `develop`:**
  - `quality_gate.sh`, `wiki_sync.sh`, `bootstrap.sh` e `card_lifecycle.sh` atualizados para resolver `.wiki/` via `git rev-parse --git-common-dir` (com bloqueio de `wiki_sync.sh commit` em worktrees ligadas) e `FRONTAL_COMMIT_EDITMSG` via `git rev-parse --git-path`.
  - `.agents/scripts/worktree.sh` (`create`/`list`/`clean`) criado posicionando worktrees fora da raiz (`../frontal-wt/<branch>`) com `target/` isolado.
  - `.github/workflows/ci.yml` expandido para `push`/`pull_request` em `main` e `develop` com `concurrency` (`cancel-in-progress: true`), sintaxe de `.agents/scripts/*.sh` e `quality_gate.sh --full`.
  - Gatilho/contador de auditoria a cada 10 bumps integrado em `card_lifecycle.sh` (`audit-status`, `check` e `tag`).

---

## 7. Bloqueio Pré-Merge (`develop` -> `main`) — Estabilização de Runtime

- [x] **9 itens de estabilização de runtime implementados e cobertos por testes automatizados** (`120f0ea`..`c0c5860`; `quality_gate.sh --full` aprovado com 360 testes — 21 unitários + 339 integração — sem `ATOMIC_OVERRIDE`).
- [ ] **Validação manual interativa em TTY real (`cargo run --release`)** pendente para liberação final do merge `develop` -> `main`.
- **Checklist executável com causas raiz, arquivos/linhas, correções objetivas e critérios de teste:** [`runtime_stabilization_checklist.md`](./runtime_stabilization_checklist.md).
