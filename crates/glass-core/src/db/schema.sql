PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS chats (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    origin TEXT NOT NULL CHECK (origin IN ('me', 'voice', 'neon', 'claude', 'agent')),
    sender_label TEXT,
    folder_id TEXT,
    model_id TEXT NOT NULL,
    lm_response_id TEXT,
    status TEXT NOT NULL DEFAULT 'idle' CHECK (status IN ('idle', 'queued', 'loading', 'thinking', 'tool_running', 'streaming', 'completed', 'failed', 'cancelled')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS messages (
    id TEXT PRIMARY KEY NOT NULL,
    chat_id TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('user', 'assistant', 'system', 'orchestrator')),
    created_at TEXT NOT NULL,
    tok_per_sec REAL,
    ttft_ms INTEGER,
    prompt_tokens INTEGER,
    output_tokens INTEGER,
    model_id TEXT,
    outcome TEXT,
    mark TEXT,
    FOREIGN KEY (chat_id) REFERENCES chats(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS message_blocks (
    id TEXT PRIMARY KEY NOT NULL,
    message_id TEXT NOT NULL,
    seq_index INTEGER NOT NULL,
    block_type TEXT NOT NULL CHECK (block_type IN ('thought', 'tool_call', 'tool_result', 'text')),
    content TEXT NOT NULL DEFAULT '',
    metadata_json TEXT NOT NULL DEFAULT '{}',
    FOREIGN KEY (message_id) REFERENCES messages(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS model_stats_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    model_id TEXT NOT NULL,
    timestamp TEXT NOT NULL,
    tok_per_sec REAL NOT NULL,
    ttft_ms INTEGER NOT NULL,
    context_used INTEGER NOT NULL DEFAULT 0,
    origin TEXT NOT NULL,
    success INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS test_cases (
    id TEXT PRIMARY KEY NOT NULL,
    created_at TEXT NOT NULL,
    origin TEXT NOT NULL,
    task TEXT NOT NULL,
    files_json TEXT NOT NULL DEFAULT '[]',
    model_id TEXT,
    reasoning TEXT,
    answer TEXT NOT NULL,
    expected TEXT
);

CREATE TABLE IF NOT EXISTS test_runs (
    id TEXT PRIMARY KEY NOT NULL,
    case_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    model_id TEXT NOT NULL,
    reasoning TEXT,
    answer TEXT NOT NULL,
    error TEXT,
    total_ms INTEGER NOT NULL,
    mark TEXT,
    FOREIGN KEY (case_id) REFERENCES test_cases(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS ui_state (
    key TEXT PRIMARY KEY NOT NULL,
    value_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_chats_updated_at ON chats(updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_chats_origin ON chats(origin);
CREATE INDEX IF NOT EXISTS idx_messages_chat_id ON messages(chat_id, created_at ASC);
CREATE INDEX IF NOT EXISTS idx_blocks_message_id ON message_blocks(message_id, seq_index ASC);
CREATE INDEX IF NOT EXISTS idx_test_runs_case_id ON test_runs(case_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_model_stats_model_ts ON model_stats_log(model_id, timestamp DESC);
