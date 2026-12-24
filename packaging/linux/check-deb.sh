#!/bin/sh
# Installs the .deb on a clean Ubuntu or Debian (a container, as root) and
# sees that both programs find their libraries, and that calls can run:
#   docker run --rm -v "$PWD:/src:ro" ubuntu:22.04 sh /src/packaging/linux/check-deb.sh /src/dist/ttuyrmsh_amd64.deb
# Only what the package asks for is installed: a missing dependency shows.
set -eu
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends "$1" > /dev/null
bad=0
for p in ttuyrmsh ttuyrmsh-gui; do
  if ldd "/usr/bin/$p" | grep 'not found'; then echo "$p: libraries missing"; bad=1; fi
done
# loaded only once a call runs, so ldd does not see them: sound, screens
for lib in libasound.so.2 libpulse.so.0 libpipewire-0.3.so.0 libdrm.so.2 libgbm.so.1 \
  libX11.so.6 libXfixes.so.3 libXdamage.so.1 libXrandr.so.2 libXcomposite.so.1 libXext.so.6; do
  ldconfig -p | grep -q "$lib" || { echo "calls need $lib, not installed with the package"; bad=1; }
done
ttuyrmsh --version
ttuyrmsh call --help | grep -q -- --camera-off || { echo "built without calls"; bad=1; }
ttuyrmsh call --check || bad=1
# and it updates itself through apt (root here: no password asked)
ttuyrmsh update --file "$1" > /dev/null || { echo "the package does not update itself"; bad=1; }
exit $bad
