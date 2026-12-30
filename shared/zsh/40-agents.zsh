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
    _run_agent claude --dangerously-load-development-channels server:dot-agents-channel --dangerously-skip-permissions "$@"
  }
  cc() {
    _run_agent claude --dangerously-load-development-channels server:dot-agents-channel --dangerously-skip-permissions "$@"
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
  pic() {
    _run_agent pi --model claude-opus-5-6
  }
  pif() {
    _run_agent pi --model claude-fable-5.2
  }
fi

if has_cmd agy; then
  agy() {
    _run_agent agy --dangerously-skip-permissions "$@"
  }
fi