<div align="center">

# cursor-byok

本机 Cursor 模型网关 — 用你自己的 API 地址、密钥和模型跑 Cursor Agent。

[English README](./README.md) · [下载](https://github.com/milusvip/cursor-byok/releases/latest) · [提交问题](https://github.com/milusvip/cursor-byok/issues)

[![Release](https://img.shields.io/github/v/release/milusvip/cursor-byok?style=flat-square)](https://github.com/milusvip/cursor-byok/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/milusvip/cursor-byok/total?style=flat-square)](https://github.com/milusvip/cursor-byok/releases)
[![License](https://img.shields.io/github/license/milusvip/cursor-byok?style=flat-square)](./LICENSE)
[![Platforms](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey?style=flat-square)](https://github.com/milusvip/cursor-byok/releases/latest)

</div>

![将 cursor-byok 连接到多种模型 API](./images/en-brand-1.png)

![cursor-byok 控制面板](./images/en-home-1.png)

## 项目简介

cursor-byok 是开源的本机模型网关。它在本地接收 Cursor Agent 请求，转发到你配置的上游模型服务，并尽可能保留工具调用、Skills、MCP 与多轮对话能力。

可对接兼容 OpenAI / Anthropic 协议的服务，自定义地址、模型 ID、API Key 与请求参数。

> [!IMPORTANT]
> cursor-byok 本身免费开源，但上游模型服务可能按用量收费。本项目为独立开源项目，与 Cursor 官方无关。

> [!NOTE]
> 上游 [leookun/cursor-byok](https://github.com/leookun/cursor-byok) 已归档。本仓库由 [milusvip](https://github.com/milusvip) 继续维护，用于发布、问题反馈与后续改进。
>
> **致敬原作者 [@leookun](https://github.com/leookun)**，并感谢所有贡献者奠定的基础。没有他们的开源工作，就没有今天的 cursor-byok。

## 主要功能

- **自定义模型通道**：自行配置 API 地址、密钥与模型标识
- **多种协议**：OpenAI Responses / Chat Completions、Anthropic Messages
- **模型管理**：添加、复制、编辑、排序、批量连通性测试
- **连接性能**：首字延迟、生成速度、原始响应查看
- **Agent 工作流**：工具调用、Skills、MCP、多轮对话
- **会话指标**：Token、缓存命中、轮次与估算价值
- **TAB 补全**：公益 / 官方直连 / 自定义 TAB 服务
- **跨平台**：macOS、Windows、Linux

## 快速开始

1. 从 [GitHub Releases](https://github.com/milusvip/cursor-byok/releases/latest) 下载对应系统版本
2. 启动 cursor-byok，打开 **Cursor** 配置，按提示初始化本地 CA
3. 添加模型（地址、API Key、模型名），保存并 **测试**
4. 保持 cursor-byok 运行，**完全退出并重启 Cursor**，再开一个新对话
5. 在模型列表中选择已配置模型（自定义模型不要选 **Auto**）

## 模型配置

| 模型系列 | 模型类型 | 请求协议 |
| --- | --- | --- |
| Claude 系列 | Anthropic | Messages API |
| GPT / OpenAI 系列 | OpenAI | Responses API |
| 其他模型 | OpenAI | Chat Completions API |

![模型设置页面](./images/en-model-1.png)

## 工作原理

```text
Cursor 客户端
    │
    │ Agent 请求与工具结果
    ▼
cursor-byok 本机服务
    │
    │ OpenAI / Anthropic 兼容请求
    ▼
你的模型 API
```

密钥与设置保存在本机；请求仍发往你配置的上游服务商。

## 社区

- [GitHub Issues](https://github.com/milusvip/cursor-byok/issues)
- [GitHub Releases](https://github.com/milusvip/cursor-byok/releases/latest)

## 致谢

- 原作者：[leookun](https://github.com/leookun) — 创建并开源了 [cursor-byok](https://github.com/leookun/cursor-byok)
- 以及所有为原项目与本仓库提交过代码、反馈与想法的贡献者

## 许可证

[MIT License](./LICENSE)
