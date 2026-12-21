# Naranhi

**Side-by-side EN ↔ KR bilingual contract editor with Word `.docx` compatibility, written in Rust.**

Naranhi lets you write and edit English contracts on one side and Korean translations on the other, keeping paragraph/sentence alignment, formatting, numbering, and tables intact—while exporting standard `_EN.docx` and `_KR.docx` files that open cleanly in Microsoft Word.

## Key Features

- **Side-by-Side Dual Workspace (`bilingual_split`)**: Edit the active language with a full Word-compatible layout while viewing the aligned partner language side-by-side with live scroll sync and sentence-level highlight sync.
- **Manual-Trigger LLM Translation (`bilingual-llm`)**:
  - Translate All / Selection / Single Paragraph (`Untranslated` and `Stale` paragraphs; `Manual` human-edited paragraphs are protected from accidental overwrite).
  - Supports **OpenAI-compatible** HTTP endpoints (Azure AI Foundry, OpenAI, vLLM, Ollama, LiteLLM), **Anthropic** Claude API, and local **CLI providers** (`claude_cli`, `copilot_cli`, `codex_cli`, or custom `cli`), with custom corporate CA certificate support (`ca_cert`).
  - Non-blocking background execution (`"async": true`) with SQLite translation cache (`cache.sqlite`, storing hashes + results only, never raw source text) and numeric/glossary validation warnings.
- **Glossary & Dual-Language AI Edit (`bilingual-core`)**:
  - Global (`glossary.sqlite`) and per-document terminology rules with automatic 3x correction suggestions.
  - Coordinated EN + KR AI edit proposals (`PendingEdit`) with inline diff preview and **atomic single-step Undo** (`Ctrl+Z`) across both documents.
- **Word-Compatible Atomic Pair I/O (`bilingual-io`)**:
  - Two-phase atomic save of `<Name>_EN.docx` and `<Name>_KR.docx` with rollback protection.
  - Stores alignment metadata invisibly via hidden Word bookmarks (`_bw_<id>`) and `customXml/biword.xml`, preserving styles, clause numbering, TOC flags, and metric-compatible font substitutes (`Calibri → Carlito`, `Cambria → Caladea`, `Arial → Liberation Sans`, `Times New Roman → Liberation Serif`).
- **Agent & MCP Integration (`wordcraft-mcp`)**:
  - Exposes `bw_get_paragraphs`, `bw_set_text`, `bw_translate`, `bw_edit`, `bw_list_pending`, `bw_glossary_get`, `bw_glossary_suggest`, and `bw_save` over MCP with `--automation-read-root` / `--automation-write-root` confinement.
  - Agents cannot approve `PendingEdit` or add glossary entries directly—final contract wording always requires human approval.

## Architecture

| Crate | Layer | Role |
| --- | --- | --- |
| `bilingual-core` | L0 | Paragraph/sentence alignment model, 4-rule state machine, contract sentence splitter, glossary, diff |
| `bilingual-llm` | L2 | LLM providers (`openai_compatible`, `anthropic`, `MockProvider`), prompt/JSON validation, SQLite cache & glossary store |
| `bilingual-io` | L3 | Atomic `_EN.docx`/`_KR.docx` pair I/O, hidden bookmarks, `customXml/biword.xml` sidecar, font/structure sync |
| `wordcraft-engine` | L4 | `bilingual.*` commands, live canvas-to-bilingual sync, unified dual-document Undo, background job polling |
| `wordcraft-mcp` | L5 | `bw_*` MCP tools with human-approval guardrails and automation root confinement |
| `wordcraft-ui-egui` | L6 | `Translate` ribbon tab, `Translation Assistant` task pane, side-by-side split view |

## Quick Start

```sh
git clone https://github.com/Hannoah/Naranhi
cd Naranhi
cargo run --release -p wordcraft
```

For LLM provider configuration (`%APPDATA%\Naranhi\config.toml` / `~/.config/naranhi/config.toml` with OS keychain `keychain:<entry>` references) and MCP setup for Claude Code, GitHub Copilot CLI, and Antigravity, see [docs/naranhi-setup.md](docs/naranhi-setup.md).

## Upstream Attribution & License

- **License**: Distributed under the **MIT License** ([LICENSE](LICENSE), [LICENSE-MIT](LICENSE-MIT)).
- **Upstream Attribution**: Naranhi is an independent fork based on [WordCraft](https://github.com/storytold/wordcraft) by the ArtCraft team and the WordCraft contributors (originally dual-licensed under MIT OR Apache-2.0; see [LICENSE-APACHE](LICENSE-APACHE), [NOTICE](NOTICE), and [ATTRIBUTION.md](ATTRIBUTION.md)).
- Naranhi is not affiliated with, sponsored by, or endorsed by the ArtCraft Team. All ArtCraft trademarks, wordmarks, and brand assets (`docs/brand/`) have been removed from this fork in accordance with the upstream brand license.
