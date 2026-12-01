<div align="center">

# cursor-byok

Local Cursor model gateway — use your own API endpoints, keys, and models with Cursor Agent.

[中文说明](./README-CN.md) · [Download](https://github.com/milusvip/cursor-byok/releases/latest) · [Issues](https://github.com/milusvip/cursor-byok/issues)

[![Release](https://img.shields.io/github/v/release/milusvip/cursor-byok?style=flat-square)](https://github.com/milusvip/cursor-byok/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/milusvip/cursor-byok/total?style=flat-square)](https://github.com/milusvip/cursor-byok/releases)
[![License](https://img.shields.io/github/license/milusvip/cursor-byok?style=flat-square)](./LICENSE)
[![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey?style=flat-square)](https://github.com/milusvip/cursor-byok/releases/latest)

</div>

![Connect cursor-byok to a wide range of model APIs](./images/en-brand-1.png)

![cursor-byok dashboard](./images/en-home-1.png)

## About

cursor-byok is an open-source local model gateway for Cursor. It runs on your machine, receives Cursor Agent requests, forwards them to the providers you configure, and preserves tool calling, Skills, MCP, and multi-turn conversations where possible.

You can connect OpenAI- and Anthropic-compatible services, customize endpoints, model IDs, API keys, and request parameters.

> [!IMPORTANT]
> cursor-byok is free and open source, but upstream model APIs may charge for usage. This project is independent and not affiliated with or endorsed by Cursor.

> [!NOTE]
> The upstream project [leookun/cursor-byok](https://github.com/leookun/cursor-byok) is archived. This repository is continuously maintained by [milusvip](https://github.com/milusvip) for releases, issue reports, and further improvements.
>
> **Tribute to the original author [@leookun](https://github.com/leookun)**, and thanks to every contributor who laid the foundation. cursor-byok would not exist without their open-source work.

## Features

- **Bring your own model channels:** Configure endpoint, credentials, and model IDs.
- **Multiple API protocols:** OpenAI Responses / Chat Completions and Anthropic Messages compatible APIs.
- **Model management:** Add, duplicate, edit, reorder, and batch-test model configs.
- **Connection benchmarks:** Time to first token, generation speed, and raw provider responses.
- **Agent workflows:** Tool calling, Skills, MCP, and multi-turn conversations.
- **Session metrics:** Token usage, cache hit rate, conversation turns, estimated value.
- **TAB completion modes:** Public / official / custom TAB service.
- **Cross-platform:** macOS, Windows, and Linux.

## Quick Start

1. Download the latest build from [GitHub Releases](https://github.com/milusvip/cursor-byok/releases/latest).
2. Launch cursor-byok, open **Cursor** settings, and initialize the local CA if prompted.
3. Add a model (endpoint, API key, model ID), save, and run **Test**.
4. Keep cursor-byok running, then fully quit and restart Cursor and start a **new** chat.
5. Select the configured model (do not use **Auto** for custom models).

## Model Configuration

| Model family | Type | Protocol |
| --- | --- | --- |
| Claude | Anthropic | Messages API |
| GPT / OpenAI | OpenAI | Responses API |
| Other | OpenAI | Chat Completions API |

![cursor-byok model settings](./images/en-model-1.png)

## How It Works

```text
Cursor client
    │
    │ Agent requests and tool results
    ▼
cursor-byok local service
    │
    │ OpenAI- / Anthropic-compatible requests
    ▼
Your model API
```

Keys and settings stay on your machine; requests still go to the provider you configure.

## Community

- [GitHub Issues](https://github.com/milusvip/cursor-byok/issues)
- [GitHub Releases](https://github.com/milusvip/cursor-byok/releases/latest)

## Acknowledgments

- Original author: [leookun](https://github.com/leookun) — created and open-sourced [cursor-byok](https://github.com/leookun/cursor-byok)
- And everyone who contributed code, feedback, or ideas to the original project and this repository

## License

MIT — see [LICENSE](./LICENSE).
