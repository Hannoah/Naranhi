# Naranhi 설정 및 운영 가이드 (Setup & Operations)

Naranhi는 WordCraft(`storytold/wordcraft` v0.21.0) 포크 기반의 이중언어(EN ↔ KR) 계약서 편집기입니다.

## 1. LLM 공급자 설정 (`%APPDATA%\Naranhi\config.toml`)

API 키는 평문으로 설정 파일에 넣지 말고, 반드시 OS 키체인 참조(`keychain:<entry>`)만 사용합니다.

```toml
[provider.claude_cli]
kind = "claude_cli"    # 설치된 Claude Code CLI 사용 (claude -p --output-format text)
model = ""             # 비워두면 CLI 기본 모델 사용
max_concurrency = 2
timeout_secs = 120

[provider.copilot_cli]
kind = "copilot_cli"   # 설치된 GitHub Copilot CLI 사용
model = ""
max_concurrency = 2
timeout_secs = 120

[provider.codex_cli]
kind = "codex_cli"     # 설치된 OpenAI Codex CLI 사용
model = ""
max_concurrency = 2
timeout_secs = 120

[provider.foundry]
kind = "openai_compatible"
base_url = "https://<resource>.openai.azure.com/openai/v1"
model = "<deployment-name>"
api_key_ref = "keychain:naranhi-foundry"
ca_cert = ""          # 사내 CA PEM 경로(필요 시)
max_concurrency = 4
timeout_secs = 60
internal = true       # 사내 공급자 전용 문서에서도 허용

[provider.ollama]
kind = "openai_compatible"
base_url = "http://127.0.0.1:11434/v1"
model = "qwen2.5:14b"
api_key_ref = ""
max_concurrency = 2
timeout_secs = 120
internal = true

[provider.claude_api]
kind = "anthropic"
base_url = "https://api.anthropic.com"
model = "claude-sonnet-4-20250514"
api_key_ref = "keychain:naranhi-claude"
max_concurrency = 4
timeout_secs = 60
internal = false

[routing]
full = "claude_cli"
selection = "claude_cli"
```

## 2. 실행 방법

```powershell
# 데스크톱 앱 실행
cargo run -p wordcraft

# 빠른 개발 빌드(워크스페이스 크레이트 최적화 끔)
$env:CARGO_PROFILE_DEV_OPT_LEVEL = '0'
cargo build -p wordcraft-cli -p wordcraft
```

## 3. MCP 에이전트 연동

보안을 위해 `--automation-read-root`와 `--automation-write-root`를 항상 지정합니다.
에이전트는 `bw_edit`으로 AI 편집 제안(`PendingEdit`)만 남길 수 있으며, 최종 승인(`bilingual.approveEdit`)과 사전 직접 추가(`bilingual.glossaryAdd`)는 차단됩니다.

- **열린 창에 연결**: 앱에서 `File › Options › Agents › Let AI agents use this window`를 켜고, 앱의 에이전트 폴더(기본: `Documents\ArtCraft\Agents\WordCraft`)를 `--automation-read-root` / `--automation-write-root`로 전달합니다. (`--connect` 플래그는 WordCraft v0.21.0에서 제거/무시되며 `agent-connection.json`으로 자동 연결됩니다.)
- **헤드리스 모드**: `--headless --automation-read-root <DIR> --automation-write-root <DIR>`를 사용합니다.

### Claude Code
```sh
claude mcp add naranhi -- target/debug/wordcraft-cli mcp \
  --automation-read-root "C:\path\to\contracts" \
  --automation-write-root "C:\path\to\contracts"
```

### GitHub Copilot CLI (`~/.copilot/mcp-config.json`)
```json
{
  "mcpServers": {
    "naranhi": {
      "command": "C:\\Work\\Naranhi\\target\\debug\\wordcraft-cli.exe",
      "args": [
        "mcp",
        "--automation-read-root", "C:\\path\\to\\contracts",
        "--automation-write-root", "C:\\path\\to\\contracts"
      ]
    }
  }
}
```

### Antigravity (`.agents/mcp_config.json`)
```json
{
  "mcpServers": {
    "naranhi": {
      "command": "C:\\Work\\Naranhi\\target\\debug\\wordcraft-cli.exe",
      "args": [
        "mcp",
        "--automation-read-root", "C:\\path\\to\\contracts",
        "--automation-write-root", "C:\\path\\to\\contracts"
      ]
    }
  }
}
```

## 4. 제공 MCP 도구 (`bw_*`)

| 도구 | 설명 |
| --- | --- |
| `bw_get_paragraphs` | 문단 ID, EN/KR 문장, 대응 링크, 상태, 경고 목록 조회 |
| `bw_set_text` | 한쪽 문단 수정(원문 수정 시 `Stale`, 번역 수정 시 `Manual`) |
| `bw_translate` | 선택 문단 또는 전체(`all: true`) 번역 (`Manual` 건너뜀) |
| `bw_edit` | 양쪽 AI 편집 제안 스테이징(`PendingEdit` 전용) |
| `bw_list_pending` | 승인 대기·원문 변경·미번역 목록 및 개수 조회 |
| `bw_glossary_get` | 전역/문서 사전 및 제안 목록 조회 |
| `bw_glossary_suggest` | 사전 추가 제안(직접 추가는 사람 승인 필요) |
| `bw_save` | `_EN.docx` + `_KR.docx` 원자적 동시 저장 |
