#!/usr/bin/env bash
set -euo pipefail

api_key=${PRESSJET_API_KEY:-}
if [[ ${#api_key} -lt 32 ]]; then
    echo 'Set PRESSJET_API_KEY to a secret of at least 32 characters.' >&2
    exit 1
fi

umask 077
scratch=$(mktemp -d /tmp/pressjet-signing.XXXXXXXX)
children=()

cleanup() {
    if ((${#children[@]})); then
        kill "${children[@]}" 2>/dev/null || true
        wait "${children[@]}" 2>/dev/null || true
    fi
    rm -rf -- "$scratch"
}

wait_for_listener() {
    local port=$1 pid=$2
    for attempt in {1..50}; do
        if (</dev/tcp/127.0.0.1/"$port") 2>/dev/null; then
            return
        fi
        kill -0 "$pid" || return 1
        sleep 0.1
    done
    echo "PressJet did not open port $port." >&2
    return 1
}

trap cleanup EXIT
trap 'exit 0' TERM INT

# Start a new cluster for every process lifetime. Only processes with access to this
# private socket directory can connect to it.
initdb --pgdata="$scratch/db" --no-sync --locale=C --encoding=UTF8 \
    --auth-local=peer --auth-host=reject >/dev/null
postgres -D "$scratch/db" -h '' -k "$scratch" -c shared_buffers=16MB \
    -c dynamic_shared_memory_type=mmap &
children+=("$!")
for attempt in {1..50}; do
    if pg_isready --quiet -h "$scratch" -d postgres; then
        break
    fi
    kill -0 "${children[0]}"
    sleep 0.1
done
pg_isready --quiet -h "$scratch" -d postgres

export PRESSJET_SIGNING_DATABASE_URL="host=$scratch user=postgres dbname=postgres"
PRESSJET_SIGNING_LINK_SECRET=$(openssl rand -base64 32 | tr '/+' '_-' | tr -d '=\n')
export PRESSJET_SIGNING_LINK_SECRET
export PRESSJET_SIGNING_PROJECTS='{"default":{"project":"Signing demo","templates":["signing-demo"]}}'
export PRESSJET_SIGNING_EMAIL=off
export PRESSJET_TEMPLATE_DIR=/opt/pressjet/demo/templates

# Make a disposable signing identity for the signing worker and the PDF API.
openssl req -x509 -newkey rsa:2048 -noenc -sha256 -days 2 \
    -subj '/CN=PressJet Signing Demo' -addext 'basicConstraints=critical,CA:FALSE' \
    -addext 'keyUsage=critical,digitalSignature,nonRepudiation' \
    -keyout "$scratch/key.pem" -out "$scratch/cert.pem" 2>"$scratch/openssl.log" || {
    cat "$scratch/openssl.log" >&2
    exit 1
}
passphrase=$(openssl rand -hex 24)
openssl pkcs12 -export -inkey "$scratch/key.pem" -in "$scratch/cert.pem" \
    -passout "pass:$passphrase" -out "$scratch/identity.p12"
identity=$(base64 -w0 "$scratch/identity.p12")
rm -- "$scratch/key.pem" "$scratch/cert.pem" "$scratch/identity.p12"

PRESSJET_SIGNING_P12_BASE64="$identity" PRESSJET_SIGNING_P12_PASSPHRASE="$passphrase" \
    pressjet signing worker &
children+=("$!")
PRESSJET_PORT=8091 pressjet signing serve &
signing_pid=$!
children+=("$signing_pid")
PRESSJET_SIGNING_P12_BASE64="$identity" PRESSJET_SIGNING_P12_PASSPHRASE="$passphrase" \
    PRESSJET_HOST=127.0.0.1 PRESSJET_PORT=8092 pressjet serve &
pdf_pid=$!
children+=("$pdf_pid")

# Expose both services through the same public port once they are ready.
wait_for_listener 8091 "$signing_pid"
wait_for_listener 8092 "$pdf_pid"
nginx -p "$scratch/" -c /opt/pressjet/demo/nginx.conf &
children+=("$!")

# Exit if any service stops so the container does not keep serving a partial flow.
wait -n "${children[@]}"
