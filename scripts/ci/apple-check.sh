#!/usr/bin/env bash
# Run the macOS binaries that Linux built, on a Mac.
#
#   apple-check.sh <directory holding bynk and bynk-lsp>
#
# It checks what only a Mac can: that both start (every library and symbol the linker was told about
# is really there), that the signature holds, that bynk works on a project, and that HTTPS trusts
# what the Mac trusts. The last is the one place bynk calls Apple's frameworks, so it is tested
# against a local server whose private certificate authority is refused before the Mac trusts it and
# accepted after. Nothing here needs the network. It adds that authority to the System keychain with
# sudo, so run it on a throwaway runner only.
set -euo pipefail

bin="$(cd "${1:?usage: apple-check.sh <directory>}" && pwd)"
fail() { echo "::error::apple-check: $*" >&2; exit 1; }
work="$(mktemp -d)"
server=""
trap '[ -z "$server" ] || kill "$server" 2>/dev/null || true; rm -rf "$work"' EXIT

sw_vers
for b in bynk bynk-lsp; do
  echo "$b: $(lipo -archs "$bin/$b")"
  "$bin/$b" --version </dev/null
  if [ "$(uname -m)" = arm64 ]; then codesign --verify --strict --verbose=2 "$bin/$b"; fi
done

"$bin/bynk" new "$work/hello"
(cd "$work/hello" && "$bin/bynk" check . && "$bin/bynk" fmt --check .)

cd "$work"
printf '[req]\ndistinguished_name=dn\nx509_extensions=ca\nprompt=no\n[dn]\nCN=bynk release check\n[ca]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign\nsubjectKeyIdentifier=hash\n' > ca.cnf
printf '[req]\ndistinguished_name=dn\nprompt=no\n[dn]\nCN=localhost\n' > leaf.cnf
printf 'subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\nbasicConstraints=critical,CA:FALSE\n' > leaf.ext
openssl=/usr/bin/openssl # macOS's own: the image may hold others, which read the config differently
"$openssl" req -x509 -newkey rsa:2048 -nodes -days 2 -sha256 -config ca.cnf -keyout ca.key -out ca.pem 2>/dev/null
"$openssl" req -newkey rsa:2048 -nodes -config leaf.cnf -keyout leaf.key -out leaf.csr 2>/dev/null
"$openssl" x509 -req -sha256 -days 2 -in leaf.csr -CA ca.pem -CAkey ca.key -CAcreateserial -extfile leaf.ext -out leaf.pem 2>/dev/null
mkdir empty registry
cat > serve.py <<'P'
import http.server, socketserver, ssl
# Not an HTTPServer: that one looks its own name up in DNS first, which can hang on a macOS runner.
server = socketserver.ThreadingTCPServer(("localhost", 0), http.server.SimpleHTTPRequestHandler)
tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
tls.load_cert_chain("../leaf.pem", "../leaf.key")
server.socket = tls.wrap_socket(server.socket, server_side=True)
with open("../port.tmp", "w") as f:
    f.write(str(server.server_address[1]))
import os
os.rename("../port.tmp", "../port")
server.serve_forever()
P
(cd empty && exec python3 ../serve.py) 2> server.log &
server=$!
for _ in $(seq 600); do [ -f port ] && break; sleep 0.1; done
[ -f port ] || { cat server.log; fail "the local server did not start"; }
printf '[package]\nname = "acme/x"\nversion = "0.1.0"\n\n[registries.acme-internal]\nindex = "https://localhost:%s"\norganisations = ["acme"]\n' "$(cat port)" > registry/bynk.toml

ask() { "$bin/bynk" search acme/money --path registry 2>&1 || true; }
before="$(ask)"; echo "before: $before"
case "$before" in *UnknownIssuer*) ;; *) fail "a certificate the Mac does not trust was not refused" ;; esac
sudo security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain ca.pem
after="$(ask)"; echo "after: $after"
# The server holds no registry, so getting as far as a missing config.json means HTTPS worked.
case "$after" in *"has no \`config.json\`"*) ;; *) fail "HTTPS does not trust what the Mac trusts" ;; esac
echo "the binaries in $bin run on this Mac"
