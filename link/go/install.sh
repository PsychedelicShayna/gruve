#!/bin/sh
# Builds and installs voiceportald as a user systemd service and starts it.
# Re-running upgrades the binary and restarts the unit.
set -eu
cd "$(dirname "$0")"
./build.sh
bin=./out/voiceportald

bin_dir="${XDG_BIN_HOME:-$HOME/.local/bin}"
unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
cfg_dir="${XDG_CONFIG_HOME:-$HOME/.config}/voiceportald"

command -v pactl >/dev/null || { echo "pactl not found; the daemon needs it to load module-pipe-source" >&2; exit 1; }
command -v pw-dump >/dev/null || { echo "pw-dump not found; the daemon needs it to observe PipeWire source demand" >&2; exit 1; }


if [ ! -f "$cfg_dir/config" ]; then
	if [ ! -f "$cfg_dir/tls/server-cert.pem" ] || [ ! -f "$cfg_dir/tls/server-key.pem" ]; then
		"$bin" -init-tls "$cfg_dir/tls"
	fi
	token=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
	install -Dm600 /dev/null "$cfg_dir/config"
	cat >"$cfg_dir/config" <<EOF
# voiceportald configuration. Token and TLS identity are required for networking.
# listen=:47225
token=$token
tls_cert=$cfg_dir/tls/server-cert.pem
tls_key=$cfg_dir/tls/server-key.pem
# source_name=voiceportal
# description=Voice Portal (phone mic)
# max_buffer=150ms
# clipboard=on
# paste_method=ctrl+v   # ctrl+v, ctrl+shift+v, ctrl+insert, p, type, none
EOF
	echo "wrote private $cfg_dir/config; provision its token to the phone without logging it"
fi

# Fail before replacing a working installation if this is a legacy config.
# A pre-0.5 phone is intentionally incompatible: coordinate its APK upgrade.
"$bin" -config "$cfg_dir/config" -check-config
install -Dm755 "$bin" "$bin_dir/voiceportald.next"
mv -f "$bin_dir/voiceportald.next" "$bin_dir/voiceportald"
install -Dm644 voiceportald.service "$unit_dir/voiceportald.service"

systemctl --user daemon-reload
systemctl --user enable --now voiceportald.service
systemctl --user restart voiceportald.service
systemctl --user --no-pager --lines=3 status voiceportald.service
