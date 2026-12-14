#!/usr/bin/env bash
# Real LLM for Meridian without a cloud key: llama.cpp router (chat + embedding GGUF) behind the
# compat shim. Then in .env:
#   OPENAI_BASE_URL=http://host.docker.internal:8081/v1
#   OPENAI_API_KEY=local-llama
# and `docker compose up -d meridian`.
#
#   CHAT_GGUF=/path/Qwen3-1.7B-Q4_K_M.gguf EMBED_GGUF=/path/Qwen3-Embedding-0.6B-Q8_0.gguf scripts/local-llm/run.sh
#
# Needs llama.cpp (`brew install llama.cpp`). Model names are the ones the app asks Meridian for.
set -euo pipefail
: "${CHAT_GGUF:?set CHAT_GGUF}" "${EMBED_GGUF:?set EMBED_GGUF}"
dir=$(cd "$(dirname "$0")" && pwd)
presets=$(mktemp -t mypal-llm.XXXXXX)
cat > "$presets" <<INI
[gpt-4o-mini]
model = $CHAT_GGUF
reasoning-budget = 0
ctx-size = 8192
jinja = true

[text-embedding-3-small]
model = $EMBED_GGUF
embeddings = true
pooling = last
ctx-size = 2048
INI
python3 -I "$dir/compat.py" 8081 http://127.0.0.1:8090 &
trap 'kill $! 2>/dev/null' EXIT
llama-server --models-preset "$presets" --host 127.0.0.1 --port 8090 --models-max 2
