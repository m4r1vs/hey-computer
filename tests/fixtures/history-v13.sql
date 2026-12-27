-- A history database as schema v13 left it, for the test of the step to v14 (`src/store.rs`).
-- The rows are written by hand. Never change this file: it stands for the databases that exist.

CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

CREATE TABLE schedules (
    id                   INTEGER PRIMARY KEY AUTOINCREMENT,
    name                 TEXT    NOT NULL UNIQUE,
    enabled              INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    schedule_spec        TEXT    NOT NULL,
    prompt               TEXT    NOT NULL DEFAULT '',
    profile              TEXT    NOT NULL DEFAULT '',
    script               TEXT    NOT NULL DEFAULT '',
    no_agent             INTEGER NOT NULL DEFAULT 0 CHECK (no_agent IN (0, 1)),
    suppress_token       TEXT,
    failure_deliver      TEXT    NOT NULL DEFAULT 'notify'
                         CHECK (failure_deliver IN ('notify', 'log', 'silent')),
    max_runs             INTEGER,
    expires_at           INTEGER,
    run_count            INTEGER NOT NULL DEFAULT 0,
    consecutive_failures INTEGER NOT NULL DEFAULT 0,
    next_run_at          INTEGER,
    last_run_at          INTEGER,
    last_status          TEXT,
    last_error           TEXT,
    created_at           INTEGER NOT NULL,
    updated_at           INTEGER NOT NULL,
    managed              INTEGER NOT NULL DEFAULT 0 CHECK (managed IN (0, 1))
) STRICT;

CREATE INDEX idx_schedules_due ON schedules(next_run_at ASC)
    WHERE enabled = 1 AND next_run_at IS NOT NULL;

CREATE TABLE coding_sessions (
    id                  TEXT PRIMARY KEY,
    cli                 TEXT NOT NULL CHECK (cli IN ('claude', 'agy')),
    conv_id             TEXT,
    project_slug        TEXT,
    cwd                 TEXT NOT NULL,
    title               TEXT NOT NULL DEFAULT '',
    model               TEXT NOT NULL DEFAULT '',
    owner               TEXT NOT NULL DEFAULT 'orchestrator' CHECK (owner IN ('orchestrator', 'transitioning', 'user')),
    status              TEXT NOT NULL DEFAULT 'spawning' CHECK (status IN ('spawning', 'idle', 'running', 'needs_attention', 'handed_off', 'handing_back', 'exited', 'failed')),
    tmux_pane           TEXT,
    tmux_window         TEXT,
    handback_requested  INTEGER NOT NULL DEFAULT 0 CHECK (handback_requested IN (0, 1)),
    created_at          INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL,
    handed_off_at       INTEGER,
    last_summary        TEXT NOT NULL DEFAULT '',
    last_error          TEXT,
    parent_turn_id      INTEGER,
    pending_question_json TEXT,
    last_output_path    TEXT
, target_host TEXT NOT NULL DEFAULT 'local', sandbox_id TEXT) STRICT;

CREATE INDEX idx_coding_sessions_project ON coding_sessions(project_slug, updated_at DESC)
    WHERE project_slug IS NOT NULL;

CREATE INDEX idx_coding_sessions_status ON coding_sessions(status, updated_at DESC);

CREATE TABLE turns (
    id                    INTEGER PRIMARY KEY AUTOINCREMENT,
    lane                  TEXT    NOT NULL CHECK (lane IN ('thread', 'automated', 'caller', 'restricted')),
    status                TEXT    NOT NULL CHECK (status IN (
                              'queued', 'running', 'needs_attention',
                              'completed', 'suppressed', 'failed', 'cancelled'
                          )),
    profile               TEXT    NOT NULL DEFAULT '',
    session_id            TEXT,
    conversation_id       INTEGER NOT NULL,
    created_at            INTEGER NOT NULL,
    started_at            INTEGER,
    finished_at           INTEGER,
    request               TEXT    NOT NULL,
    answer                TEXT    NOT NULL DEFAULT '',
    denied_json           TEXT    NOT NULL DEFAULT '[]',
    attachments_json      TEXT    NOT NULL DEFAULT '[]',
    fail_reason           TEXT,
    error_message         TEXT,
    suppressed_token      TEXT,
    widgets_json          TEXT    NOT NULL DEFAULT '[]',
    origin                TEXT    NOT NULL DEFAULT 'cli'
                          CHECK (origin IN ('cli', 'voice', 'typed', 'schedule', 'schedule_script', 'distill')),
    schedule_id           INTEGER,
    hidden                INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1)),
    caller                TEXT,
    project_slug          TEXT,
    status_notes_json     TEXT    NOT NULL DEFAULT '[]',
    pending_question_json TEXT,
    tool_icons_json       TEXT    NOT NULL DEFAULT '[]',
    thread_hop            INTEGER NOT NULL DEFAULT 0
, origin_device_id TEXT, origin_host TEXT, origin_platform TEXT, origin_location TEXT) STRICT;

CREATE INDEX idx_turns_status_id        ON turns(status, id DESC);

CREATE INDEX idx_turns_lane_id          ON turns(lane, id DESC);

CREATE INDEX idx_turns_created_at       ON turns(created_at DESC);

CREATE INDEX idx_turns_conversation_id  ON turns(conversation_id, id ASC);

CREATE INDEX idx_turns_active           ON turns(id) WHERE status IN ('queued', 'running', 'needs_attention');

CREATE INDEX idx_turns_schedule_id      ON turns(schedule_id, id DESC) WHERE schedule_id IS NOT NULL;

CREATE INDEX idx_turns_distill          ON turns(created_at DESC, id DESC)
    WHERE lane = 'thread'
      AND status = 'completed'
      AND hidden = 0
      AND schedule_id IS NULL
      AND origin NOT IN ('schedule', 'schedule_script', 'distill');

CREATE INDEX idx_turns_project_slug     ON turns(project_slug, id DESC)
    WHERE project_slug IS NOT NULL;

CREATE VIEW recallable_turns AS
SELECT id, request, answer
FROM turns
WHERE status = 'completed'
  AND length(trim(answer)) > 0
  AND hidden = 0
  AND lane != 'restricted';

CREATE VIRTUAL TABLE turns_fts USING fts5(
    request,
    answer,
    content='recallable_turns',
    content_rowid='id',
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER turns_ai AFTER INSERT ON turns
WHEN NEW.status = 'completed' AND length(trim(NEW.answer)) > 0 AND NEW.hidden = 0 AND NEW.lane != 'restricted'
BEGIN
    INSERT INTO turns_fts(rowid, request, answer)
    VALUES (NEW.id, NEW.request, NEW.answer);
END;

CREATE TRIGGER turns_ad AFTER DELETE ON turns
WHEN OLD.status = 'completed' AND length(trim(OLD.answer)) > 0 AND OLD.hidden = 0 AND OLD.lane != 'restricted'
BEGIN
    INSERT INTO turns_fts(turns_fts, rowid, request, answer)
    VALUES ('delete', OLD.id, OLD.request, OLD.answer);
END;

CREATE TRIGGER turns_au AFTER UPDATE OF status, request, answer, hidden, lane ON turns
BEGIN
    INSERT INTO turns_fts(turns_fts, rowid, request, answer)
        SELECT 'delete', OLD.id, OLD.request, OLD.answer
        WHERE OLD.status = 'completed' AND length(trim(OLD.answer)) > 0 AND OLD.hidden = 0 AND OLD.lane != 'restricted';
    INSERT INTO turns_fts(rowid, request, answer)
        SELECT NEW.id, NEW.request, NEW.answer
        WHERE NEW.status = 'completed' AND length(trim(NEW.answer)) > 0 AND NEW.hidden = 0 AND NEW.lane != 'restricted';
END;

CREATE TABLE draft_checkpoints (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    turn_id          INTEGER,
    token            TEXT    NOT NULL UNIQUE,
    channel          TEXT    NOT NULL,
    app_name         TEXT    NOT NULL,
    sender           TEXT    NOT NULL,
    chat_target      TEXT    NOT NULL DEFAULT '',
    source_notif_id  INTEGER,
    window_class     TEXT    NOT NULL DEFAULT '',
    context_note     TEXT    NOT NULL DEFAULT '',
    draft_text       TEXT    NOT NULL DEFAULT '',
    status           TEXT    NOT NULL DEFAULT 'pending'
                     CHECK (status IN ('pending', 'consumed', 'dismissed', 'expired')),
    consumed_action  TEXT
                     CHECK (consumed_action IS NULL OR consumed_action IN ('copy', 'paste', 'edit', 'dismiss')),
    created_at       INTEGER NOT NULL,
    expires_at       INTEGER NOT NULL,
    consumed_at      INTEGER
) STRICT;

CREATE INDEX idx_draft_checkpoints_expires
    ON draft_checkpoints(expires_at ASC)
    WHERE status = 'pending';

CREATE INDEX idx_draft_checkpoints_turn_id
    ON draft_checkpoints(turn_id)
    WHERE turn_id IS NOT NULL;

CREATE INDEX idx_draft_checkpoints_chat
    ON draft_checkpoints(channel, chat_target)
    WHERE status = 'pending';

CREATE INDEX idx_draft_checkpoints_source_notif
    ON draft_checkpoints(source_notif_id)
    WHERE source_notif_id IS NOT NULL;

CREATE INDEX idx_coding_sessions_parent_turn
                 ON coding_sessions(parent_turn_id)
                 WHERE parent_turn_id IS NOT NULL;

CREATE TABLE devices (
    id                TEXT PRIMARY KEY,
    name              TEXT NOT NULL UNIQUE,
    role              TEXT NOT NULL CHECK (role IN ('host_node', 'mobile', 'cli', 'web')),
    platform          TEXT NOT NULL DEFAULT '',
    cert_serial       TEXT UNIQUE,
    cert_fingerprint  TEXT,
    capabilities_json TEXT NOT NULL DEFAULT '[]',
    online            INTEGER NOT NULL DEFAULT 0 CHECK (online IN (0, 1)),
    locked            INTEGER NOT NULL DEFAULT 0 CHECK (locked IN (0, 1)),
    location_tag      TEXT NOT NULL DEFAULT '',
    last_seen_at      INTEGER,
    created_at        INTEGER NOT NULL,
    revoked_at        INTEGER
) STRICT;

CREATE TABLE enrollment_tokens (
    token_hash        TEXT PRIMARY KEY,
    device_name       TEXT NOT NULL,
    role              TEXT NOT NULL CHECK (role IN ('host_node', 'mobile', 'cli', 'web')),
    capabilities_json TEXT NOT NULL DEFAULT '[]',
    created_at        INTEGER NOT NULL,
    expires_at        INTEGER NOT NULL,
    used_at           INTEGER,
    used_by_device_id TEXT
) STRICT;

CREATE TABLE audit_log (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at INTEGER NOT NULL,
    actor      TEXT NOT NULL,
    device_id  TEXT,
    turn_id    INTEGER,
    event_type TEXT NOT NULL,
    summary    TEXT NOT NULL,
    outcome    TEXT NOT NULL CHECK (outcome IN ('ok', 'denied', 'error')),
    meta_json  TEXT NOT NULL DEFAULT '{}'
) STRICT;

CREATE INDEX idx_audit_log_created_at
    ON audit_log(created_at DESC, id DESC);

CREATE TABLE webauthn_credentials (
    credential_id   TEXT PRIMARY KEY,
    label           TEXT NOT NULL,
    credential_json TEXT NOT NULL,
    created_at      INTEGER NOT NULL,
    last_used_at    INTEGER
) STRICT;

CREATE TABLE web_sessions (
    session_hash  TEXT PRIMARY KEY,
    credential_id TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    expires_at    INTEGER NOT NULL,
    step_up_until INTEGER NOT NULL DEFAULT 0,
    revoked_at    INTEGER
) STRICT;

CREATE INDEX idx_web_sessions_expires
    ON web_sessions(expires_at ASC);

INSERT INTO meta (key, value) VALUES ('example', 'kept');

INSERT INTO schedules (id, name, schedule_spec, prompt, created_at, updated_at)
VALUES (1, 'evening-digest', 'daily 18:00', 'Sum up the day', 1700000000000, 1700000000000);

INSERT INTO devices (id, name, role, created_at)
VALUES ('dev-1', 'example-laptop', 'host_node', 1700000000000);

-- A person's own question. Its two cards have one id, as two prompts of a turn could give.
INSERT INTO turns (id, lane, status, profile, conversation_id, created_at, finished_at, request,
                   answer, widgets_json, origin, origin_device_id)
VALUES (1, 'thread', 'completed', 'fast', 1, 1700000001000, 1700000002000, 'Which trains go north?',
        'Two marmalade trains.',
        '[{"id":"widget-1","kind":"transit_board","title":"North","data":{"departures":[]}},
          {"id":"widget-1","kind":"calendar_agenda","title":"Today","data":{"events":[]}}]',
        'typed', 'dev-1');

-- What the daemon asks itself to wake a conversation. It is stored like a person's question.
INSERT INTO turns (id, lane, status, conversation_id, created_at, finished_at, request, answer)
VALUES (2, 'thread', 'completed', 1, 1700000003000, 1700000004000, 'A note arrived.', 'Noted.');

INSERT INTO turns (id, lane, status, conversation_id, created_at, finished_at, request, answer,
                   origin, schedule_id)
VALUES (3, 'automated', 'completed', 3, 1700000005000, 1700000006000, 'Sum up the day',
        'A calm day.', 'schedule', 1);

INSERT INTO turns (id, lane, status, conversation_id, created_at, finished_at, request,
                   fail_reason, error_message)
VALUES (4, 'thread', 'failed', 4, 1700000007000, 1700000008000, 'Anything new?', 'timeout',
        'Computer ran too long.');

PRAGMA user_version = 13;
