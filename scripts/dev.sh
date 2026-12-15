#!/usr/bin/env bash
# Start, stop, or restart Anvil, wallet watch, and the status page together.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
UI_URL="http://127.0.0.1:4173/"
WALLET_URL="http://127.0.0.1:4174"
RPC="http://127.0.0.1:8545"
CONFIG="${ROOT}/config/devnet.toml"

listening() {
  lsof -nP -iTCP:"$1" -sTCP:LISTEN -t >/dev/null 2>&1
}

wait_port() {
  local port="$1"
  local i
  for i in $(seq 1 100); do
    if listening "${port}"; then
      return 0
    fi
    sleep 0.1
  done
  return 1
}

stop_port() {
  local port="$1"
  local signal="$2"
  local pids
  pids="$(lsof -nP -iTCP:"${port}" -sTCP:LISTEN -t 2>/dev/null || true)"
  if [[ -z "${pids}" ]]; then
    return 0
  fi
  # shellcheck disable=SC2086
  kill "-${signal}" ${pids} 2>/dev/null || true
}

wait_port_down() {
  local port="$1"
  local i
  for i in $(seq 1 50); do
    if ! listening "${port}"; then
      return 0
    fi
    sleep 0.1
  done
  return 1
}

print_started() {
  echo "启动信息"
  echo "anvil   ${RPC}"
  echo "wallet  ${WALLET_URL}"
  echo "ui      ${UI_URL}"
}

# Double-fork into a new session so the process outlives this script.
spawn_detached() {
  local log="$1"
  shift
  /usr/bin/python3 -c '
import os, sys
log = sys.argv[1]
cmd = sys.argv[2:]
pid = os.fork()
if pid > 0:
    print(pid)
    raise SystemExit(0)
os.setsid()
fd = os.open(log, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o644)
os.dup2(fd, 1)
os.dup2(fd, 2)
os.close(fd)
devnull = os.open(os.devnull, os.O_RDONLY)
os.dup2(devnull, 0)
os.close(devnull)
os.execvp(cmd[0], cmd)
' "${log}" "$@"
}

start_all() {
  cd "${ROOT}"
  mkdir -p "${ROOT}/data"
  if listening 8545 && listening 4174 && listening 4173; then
    print_started
    return 0
  fi
  if ! listening 8545; then
    DETACH=1 "${ROOT}/scripts/devnet.sh"
  fi
  if ! listening 8545; then
    echo "anvil did not stay up; see ${ROOT}/data/anvil.log" >&2
    exit 1
  fi
  cargo build --bin wallet
  local bin="${ROOT}/target/debug/wallet"
  if ! listening 4174; then
    spawn_detached "${ROOT}/data/watch.out" "${bin}" watch --config "${CONFIG}" >/dev/null
    if ! wait_port 4174; then
      echo "wallet did not listen on 4174; see ${ROOT}/data/relayer.log" >&2
      exit 1
    fi
  fi
  if ! listening 4173; then
    : >"${ROOT}/data/ui.log"
    spawn_detached "${ROOT}/data/ui.log" "${bin}" ui --config "${CONFIG}" >/dev/null
    if ! wait_port 4173; then
      echo "ui did not listen on 4173; see ${ROOT}/data/ui.log" >&2
      exit 1
    fi
  fi
  print_started
}

stop_all() {
  stop_port 4173 TERM
  stop_port 4174 INT
  stop_port 8545 INT
  wait_port_down 4173 || stop_port 4173 KILL
  wait_port_down 4174 || stop_port 4174 KILL
  wait_port_down 8545 || stop_port 8545 KILL
  echo "已停止 anvil、wallet、ui"
}

restart_relayer() {
  stop_port 4174 INT
  wait_port_down 4174 || stop_port 4174 KILL
  cd "${ROOT}"
  mkdir -p "${ROOT}/data"
  cargo build --bin wallet
  local bin="${ROOT}/target/debug/wallet"
  spawn_detached "${ROOT}/data/watch.out" "${bin}" watch --config "${CONFIG}" >/dev/null
  if ! wait_port 4174; then
    echo "wallet did not listen on 4174; see ${ROOT}/data/relayer.log" >&2
    exit 1
  fi
  echo "已重启 wallet，anvil 未停"
  echo "wallet  ${WALLET_URL}"
}

case "${1:-}" in
  --start) start_all ;;
  --stop) stop_all ;;
  --restart)
    stop_all
    start_all
    ;;
  --restart-relayer) restart_relayer ;;
  *)
    echo "usage: ./scripts/dev.sh --start | --stop | --restart | --restart-relayer" >&2
    exit 1
    ;;
esac
