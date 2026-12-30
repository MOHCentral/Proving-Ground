# SPDX-License-Identifier: GPL-3.0-only
# Run inside a disposable Debian container. Only the archive goes to stdout.
set -eu
exec 3>&1 1>&2
repo=$1
pr=$2
sha=$3
export DEBIAN_FRONTEND=noninteractive
echo "Installing Linux build tools..."
apt-get -qq update
apt-get -qq install -y --no-install-recommends ca-certificates git cmake ninja-build g++ bison flex >/dev/null
mkdir /src /package
cd /src
git init -q
echo "Fetching PR #$pr from $repo..."
git fetch --depth=1 "https://github.com/$repo.git" "refs/pull/$pr/head"
if [ "$(git rev-parse FETCH_HEAD)" != "$sha" ]; then
    echo "The PR changed. Refresh it in Proving Ground and export again."
    exit 1
fi
git checkout -q --detach "$sha"
echo "Compiling Linux x86-64 server..."
cmake -G Ninja -B /build -DCMAKE_BUILD_TYPE=Release \
    -DBUILD_SERVER=ON -DBUILD_CLIENT=OFF -DBUILD_GAME_LIBRARIES=ON \
    -DBUILD_RENDERER_GL1=OFF -DBUILD_RENDERER_GL2=OFF -DBUILD_TESTING=OFF
cmake --build /build --parallel 4 --target omohaaded game
install -m 755 /build/Release/omohaaded /package/
install -m 644 /build/Release/game.so COPYING.txt /package/
strip --strip-unneeded /package/omohaaded /package/game.so
cat > /package/README.txt <<END
OpenMoHAA dedicated server for Linux x86-64
PR https://github.com/$repo/pull/$pr
Source https://github.com/$repo/tree/$sha

Extract into an empty directory on a Linux x86-64 host with glibc and libstdc++.
Keep omohaaded and game.so together. Supply your own game assets in main/.
To run a local test from this directory:

./omohaaded +set dedicated 1 +set net_ip 127.0.0.1 +set net_port 12203 +set g_gametype 1 +map dm/mohdm1

Enter status to check the map and quit to stop the server.
END
echo "Packaging server binaries..."
tar -C /package -czf /server.tar.gz omohaaded game.so README.txt COPYING.txt
gzip -t /server.tar.gz
cat /server.tar.gz >&3
