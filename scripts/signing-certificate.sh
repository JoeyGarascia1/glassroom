#!/bin/bash
# Makes a certificate for signing GLASSROOM on this Mac. Run it once.
#
# macOS ties the microphone permission to an app's signature. Without a certificate every build
# looks like a new app, and it asks again. The certificate stays in your login keychain and is worth
# nothing on another Mac. To undo this, delete "GLASSROOM Local Signing" in Keychain Access.
set -euo pipefail

name="GLASSROOM Local Signing"
keychain="${1:-$(security login-keychain | sed 's/^ *"//; s/"$//')}"

if security find-identity -p codesigning "$keychain" | grep -qF "\"$name\""; then
  echo "\"$name\" is there already."
  exit
fi

dir="$(mktemp -d)"
trap 'rm -rf "$dir"' EXIT
cat >"$dir/request" <<EOF
[req]
distinguished_name = name
x509_extensions = use
prompt = no
[name]
CN = $name
[use]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
EOF

# Apple's own openssl: the keychain can't read what newer ones write
if ! messages="$(/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
  -config "$dir/request" -keyout "$dir/key" -out "$dir/certificate" 2>&1)"; then
  echo "$messages" >&2
  echo "The certificate could not be made. Nothing was changed." >&2
  exit 1
fi
password="$(/usr/bin/openssl rand -hex 16)"
/usr/bin/openssl pkcs12 -export -name "$name" -inkey "$dir/key" -in "$dir/certificate" \
  -passout "pass:$password" -out "$dir/identity.p12"
security import "$dir/identity.p12" -k "$keychain" -P "$password" -T /usr/bin/codesign >/dev/null

echo "Made \"$name\". Now run scripts/install.sh."
echo "If macOS asks whether codesign may use the key, enter your Mac password and choose Always Allow."
