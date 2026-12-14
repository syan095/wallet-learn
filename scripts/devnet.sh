#!/usr/bin/env bash
# Start Anvil, deploy the vault on a fresh chain, and write config/devnet.toml.
# Chain state is saved to data/anvil-state.json next to the SQLite ledger.
# The dev-signer key stays out of this script. Anvil impersonates that funded account.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RPC="http://127.0.0.1:8545"
OWNER="0x36e6c79e20091AFB64E337F0738704f7Fe36327f"
VAULT_ADDRESS="0x0535b91b26437c62DD68cc35854c7608Db8BAd83"
STATE="${ROOT}/data/anvil-state.json"
export PATH="${HOME}/.foundry/bin:${PATH}"

# anvil_dumpState is gzip-compressed JSON. --load-state reads that JSON.
# --init cannot be combined with --dump-state, so a fresh chain is snapshotted
# once and then restarted from the snapshot.
dump_anvil_state() {
  local hex
  hex="$(cast rpc anvil_dumpState --rpc-url "${RPC}")"
  hex="${hex//\"/}"
  hex="${hex#0x}"
  printf '%s' "${hex}" | xxd -r -p | gzip -dc > "${STATE}.tmp"
  mv "${STATE}.tmp" "${STATE}"
}

if ! command -v anvil >/dev/null || ! command -v forge >/dev/null || ! command -v cast >/dev/null; then
  echo "foundry is required (anvil, forge, cast). Install it with foundryup." >&2
  exit 1
fi

if curl -sf -X POST -H 'content-type: application/json' \
  --data '{"jsonrpc":"2.0","id":1,"method":"eth_blockNumber","params":[]}' \
  "${RPC}" >/dev/null; then
  echo "something is already listening on ${RPC}" >&2
  exit 1
fi

mkdir -p "${ROOT}/data"

# A detached Anvil is not a child of this shell, so a later --stop can still find it
# after this script exits. The foreground path stays a normal background job.
launch_anvil() {
  if [[ "${DETACH:-}" == "1" ]]; then
    : >"${ROOT}/data/anvil.log"
    ANVIL_PID="$(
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
' "${ROOT}/data/anvil.log" anvil "$@"
    )"
  else
    anvil "$@" >"${ROOT}/data/anvil.log" 2>&1 &
    ANVIL_PID=$!
  fi
}

anvil_args=(--host 127.0.0.1 --port 8545 --block-time 2 --auto-impersonate)
from_genesis=0
if [[ -f "${STATE}" ]]; then
  anvil_args+=(--state "${STATE}" --state-interval 30)
else
  anvil_args+=(--init "${ROOT}/genesis.json")
  from_genesis=1
fi
launch_anvil "${anvil_args[@]}"

cleanup() {
  if [[ "${STOP_ANVIL:-}" == "1" || "${DETACH:-}" == "1" ]]; then
    kill "${ANVIL_PID}" 2>/dev/null || true
  fi
}
trap cleanup EXIT

for _ in $(seq 1 50); do
  if cast block-number --rpc-url "${RPC}" >/dev/null 2>&1; then
    break
  fi
  sleep 0.1
done
cast block-number --rpc-url "${RPC}" >/dev/null

cd "${ROOT}"
config="${ROOT}/config/devnet.toml"
if [[ "$(cast code "${VAULT_ADDRESS}" --rpc-url "${RPC}")" == "0x" ]]; then
  forge script contracts/script/Deploy.s.sol:DeployScript \
    --rpc-url "${RPC}" \
    --broadcast \
    --unlocked \
    --sender "${OWNER}"
else
  echo "loaded chain state from ${STATE}"
  if [[ ! -f "${config}" ]]; then
    grep -v '^#' "${ROOT}/config/devnet.toml.example" | sed '/^[[:space:]]*$/d' > "${config}"
  fi
fi

before="$(cast block-number --rpc-url "${RPC}")"
sleep 5
after="$(cast block-number --rpc-url "${RPC}")"
if [[ "${after}" -le "${before}" ]]; then
  echo "chain height did not advance while idle (${before} -> ${after})" >&2
  exit 1
fi

vault="$(awk -F'"' '/^vault_address/{print $2}' "${config}")"
token="$(awk -F'"' '/^token_address/{print $2}' "${config}")"
gas="$(awk -F'"' '/^gas_station/{print $2}' "${config}")"
owner_on_chain="$(cast call "${vault}" "owner()(address)" --rpc-url "${RPC}")"
if [[ "$(printf '%s' "${owner_on_chain}" | tr '[:upper:]' '[:lower:]')" != "$(printf '%s' "${OWNER}" | tr '[:upper:]' '[:lower:]')" ]]; then
  echo "vault owner ${owner_on_chain} is not ${OWNER}" >&2
  exit 1
fi

symbol="$(cast call "${token}" "symbol()(string)" --rpc-url "${RPC}" | tr -d '"')"
if [[ "${symbol}" != "TEST" ]]; then
  echo "token symbol is ${symbol}, expected TEST" >&2
  exit 1
fi

vault_eth="$(cast balance "${vault}" --rpc-url "${RPC}")"
vault_token="$(cast call "${token}" "balanceOf(address)(uint256)" "${vault}" --rpc-url "${RPC}")"
if [[ "${vault_eth}" == "0" || "${vault_token}" == "0" ]]; then
  echo "vault inventory is empty" >&2
  exit 1
fi

gas_eth="$(cast balance "${gas}" --rpc-url "${RPC}")"
if [[ "${gas_eth}" == "0" ]]; then
  echo "gas station has no ether" >&2
  exit 1
fi

while read -r account; do
  eth="$(cast balance "${account}" --rpc-url "${RPC}")"
  tokens="$(cast call "${token}" "balanceOf(address)(uint256)" "${account}" --rpc-url "${RPC}")"
  if [[ "${eth}" == "0" || "${tokens}" == "0" ]]; then
    echo "external account ${account} is missing eth or tokens" >&2
    exit 1
  fi
done < <(awk -F'"' '/^  "0x/{print $2}' "${config}")

if grep -Eq 'private_key|mnemonic|seed' "${config}"; then
  echo "generated config contains a secret field" >&2
  exit 1
fi

if [[ "${from_genesis}" -eq 1 ]]; then
  dump_anvil_state
  kill -INT "${ANVIL_PID}" 2>/dev/null || true
  if [[ "${DETACH:-}" == "1" ]]; then
    for _ in $(seq 1 50); do
      kill -0 "${ANVIL_PID}" 2>/dev/null || break
      sleep 0.1
    done
  else
    wait "${ANVIL_PID}" || true
  fi
  launch_anvil --host 127.0.0.1 --port 8545 --block-time 2 --auto-impersonate \
    --state "${STATE}" --state-interval 30
  for _ in $(seq 1 50); do
    if cast block-number --rpc-url "${RPC}" >/dev/null 2>&1; then
      break
    fi
    sleep 0.1
  done
  cast block-number --rpc-url "${RPC}" >/dev/null
  echo "chain state saved to ${STATE}"
fi

echo "devnet ready: height ${before} -> ${after}, config ${config}"
if [[ "${STOP_ANVIL:-}" == "1" ]]; then
  exit 0
fi
echo "anvil pid ${ANVIL_PID}"
trap - EXIT
if [[ "${DETACH:-}" == "1" ]]; then
  disown -h %1 2>/dev/null || true
  exit 0
fi
wait "${ANVIL_PID}"
