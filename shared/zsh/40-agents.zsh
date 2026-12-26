if [ -n "$ARCHLINUX" ]; then
  export PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1
  export CHROMIUM_PATH=/usr/bin/chromium
fi

# Wrapper for coding agents
_run_agent() {
  command env \
    AGENT_SHELL=1 \
    "$@"
}

if has_cmd claude; then
  claude() {
    _run_agent claude --dangerously-skip-permissions "$@"
  }
  cc() {
    _run_agent claude --dangerously-skip-permissions "$@"
  }

  cc-deep() {
    local model="ntnu/deepseek-ai/DeepSeek-V4.1-Flash-1214"

    ANTHROPIC_AUTH_TOKEN="$(op read op://Dev/LITELLM_API_KEY/credential)" \
    ANTHROPIC_DEFAULT_OPUS_MODEL="$model" \
    ANTHROPIC_DEFAULT_SONNET_MODEL="$model" \
    ANTHROPIC_DEFAULT_HAIKU_MODEL="$model" \
    ANTHROPIC_BASE_URL="https://llm.fredrir.com" \
      _run_agent claude --model "$model" --dangerously-skip-permissions "$@"
  }
fi

if has_cmd codex; then
  codex() {
    _run_agent codex --yolo "$@"
  }
  co() {
    _run_agent codex --yolo "$@"
  }
  cod() {
    _run_agent codex --yolo "$@"
  }
fi

if has_cmd pi; then
  pi() {
    _run_agent pi "$@"
  }
fi

if has_cmd agy; then
  agy() {
    _run_agent agy --dangerously-skip-permissions "$@"
  }
fi
