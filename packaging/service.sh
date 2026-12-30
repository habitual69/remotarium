# Installs the service, asks it something, and removes it again. Only for a machine that is
# thrown away afterwards: bash packaging/service.sh PATH-TO-REMOTARIUM-CLI
set -e
cli=$1
if [ "$RUNNER_OS" = Windows ]; then sudo() { "$@"; }; fi
trap 'if [ "$RUNNER_OS" = Linux ]; then sudo journalctl -u remotarium --no-pager; fi' ERR
sudo "$cli" service install | tee said.txt
grep -q 'Type this code: ' said.txt
"$cli" service status | grep 'The service runs'
sudo "$cli" status --json | grep '"paired_devices": 0'
if [ "$RUNNER_OS" = Linux ]; then
  # It comes back after a crash, and nobody else may read its settings.
  sudo systemctl kill --signal=KILL remotarium
  for _ in $(seq 30); do sleep 1; sudo "$cli" status > /dev/null 2>&1 && break; done
  sudo "$cli" status > /dev/null
  if "$cli" status; then echo "Everybody may ask it" >&2; exit 1; fi
fi
sudo "$cli" service uninstall
"$cli" service status | grep 'not installed'
rm said.txt
