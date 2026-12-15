{
  pkgs,
  sourceCommit ? "unknown",
}:
let
  inherit (pkgs) lib;
  version = (builtins.fromJSON (builtins.readFile ../launcher/package.json)).version;
  buildId = "nix-${version}";

  rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml;

  runtimeSrc = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../.cargo
      ../apps
      ../crates
      ../shaders
      ../third-party
    ];
  };

  launcherBuildSrc = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../launcher/src-tauri/Cargo.toml
      ../launcher/src-tauri/Cargo.lock
      ../launcher/src-tauri/build.rs
      ../launcher/src-tauri/tauri.conf.json
      ../launcher/src-tauri/icons
      ../launcher/src-tauri/capabilities
      ../launcher/src-tauri/src
      ../shaders/replace
      ../crates/larp-gpu/src/retired_shaders.rs
      ../crates/larp-game/src/settings.rs
      ../crates/larp-hle/src/modules/xgamesave/layout.rs
      ../linux/common.sh
      ../linux/run.sh
      ../linux/setup.sh
    ];
  };

  launcherUiFiles = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../launcher/index.html
      ../launcher/package.json
      ../launcher/pnpm-lock.yaml
      ../launcher/pnpm-workspace.yaml
      ../launcher/src
      ../launcher/tests
      ../launcher/tsconfig.json
      ../launcher/src-tauri/src
      ../apps/larp/src/translate/prepare.rs
      ../crates/larp-game/src/settings.rs
      ../crates/larp-hle/src/modules/gameinput/mnk.rs
    ];
  };

  launcherUiSrc = pkgs.runCommand "vodka-launcher-ui-src-${version}" { } ''
    cp -r ${launcherUiFiles} "$out"
    chmod -R u+w "$out"
    substituteInPlace "$out/launcher/pnpm-workspace.yaml" --replace-fail 'storeDir: .pnpm-store' ""
  '';

  portableSrc = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../LICENSE
      ../README.md
      ../CHANGELOG.md
      ../linux/common.sh
      ../linux/run.sh
      ../linux/setup.sh
      ../linux/README.md
      ../scripts/get-runtimes.ps1
      ../crates/larp-gpu/d3d12ma/LICENSE.txt
      ../crates/larp-gpu/d3d12ma/NOTICES.txt
      ../crates/larp-ultrawide/CREDITS.txt
    ];
  };

  shaderFingerprint = pkgs.writeText "vodka-shader-fingerprint.py" ''
    import hashlib, pathlib, sys

    root = pathlib.Path(sys.argv[1])
    names = sorted(str(p.relative_to(root)) for p in root.rglob("*") if p.is_file())
    h = hashlib.sha256()
    for name in names:
        h.update(name.encode())
        h.update(b"\0")
        h.update(hashlib.sha256((root / name).read_bytes()).digest())
    print(h.hexdigest())
  '';

  runtimeTools = [
    pkgs.bash
    pkgs.coreutils
    pkgs.gnugrep
    pkgs.gnused
    pkgs.curl
    pkgs.cabextract
    pkgs.xdg-utils
    pkgs.umu-launcher
  ];

  frontend = pkgs.stdenv.mkDerivation {
    pname = "vodka-launcher-ui";
    inherit version;
    src = launcherUiSrc;
    pnpmRoot = "launcher";
    pnpmDeps = pkgs.fetchPnpmDeps {
      pname = "vodka-launcher-ui";
      inherit version;
      src = launcherUiSrc;
      pnpm = pkgs.pnpm_11;
      fetcherVersion = 5;
      prePnpmInstall = "cd launcher";
      hash = "sha256-KcgPiKa7k+b74VQs6NLkgkR9wS7WQK8rNkIR+5JYEoo=";
    };
    nativeBuildInputs = [
      pkgs.nodejs_24
      pkgs.pnpm_11
      pkgs.pnpmConfigHook
    ];
    doCheck = true;
    buildPhase = ''
      runHook preBuild
      pnpm --dir launcher build
      runHook postBuild
    '';
    checkPhase = ''
      runHook preCheck
      pnpm --dir launcher test
      runHook postCheck
    '';
    installPhase = ''
      runHook preInstall
      mkdir -p "$out"
      cp -r launcher/dist "$out/dist"
      runHook postInstall
    '';
  };

  launcher = pkgs.rustPlatform.buildRustPackage {
    pname = "vodka-launcher";
    inherit version;
    src = launcherBuildSrc;
    cargoRoot = "launcher/src-tauri";
    buildAndTestSubdir = "launcher/src-tauri";
    cargoLock.lockFile = ../launcher/src-tauri/Cargo.lock;
    rustc = rustToolchain;
    cargo = rustToolchain;
    nativeBuildInputs = [
      pkgs.pkg-config
      pkgs.python3
    ];
    buildInputs = [
      pkgs.gtk3
      pkgs.webkitgtk_4_1
      pkgs.libsoup_3
      pkgs.openssl
      pkgs.libayatana-appindicator
      pkgs.glib-networking
      pkgs.librsvg
      pkgs.gdk-pixbuf
    ];
    env = {
      VODKA_BUILD_ID = buildId;
      VODKA_SOURCE_COMMIT = sourceCommit;
    };
    postPatch = ''
      shader_pack_sha256=$(python3 ${shaderFingerprint} "${runtime}/share/vodka/shader-replace")
      substituteInPlace launcher/src-tauri/src/pcsetup.rs \
        --replace-fail '0fa6e8f72eff21e413135767c7817a0e5c7a4218c5299b8c17e45dd4eca0fbd5' "$shader_pack_sha256"
      substituteInPlace launcher/src-tauri/src/platform/linux/paths.rs \
        --replace-fail '/usr/bin/realpath' '${lib.getExe' pkgs.coreutils "realpath"}' \
        --replace-fail '/bin/bash' '${lib.getExe pkgs.bash}' \
        --replace-fail '/bin/true' '${lib.getExe' pkgs.coreutils "true"}'
      substituteInPlace launcher/src-tauri/src/platform/linux/launch.rs \
        --replace-fail '/bin/bash' '${lib.getExe pkgs.bash}' \
        --replace-fail '/bin/sleep' '${lib.getExe' pkgs.coreutils "sleep"}'
      substituteInPlace launcher/src-tauri/src/platform/linux/desktop.rs \
        --replace-fail '/usr/bin/xdg-open' '${lib.getExe' pkgs.xdg-utils "xdg-open"}'
      substituteInPlace launcher/src-tauri/src/platform/linux/hardware.rs \
        --replace-fail '/usr/bin/nvidia-smi' 'nvidia-smi'
      substituteInPlace launcher/src-tauri/src/process/tests_linux.rs \
        --replace-fail '#!/bin/bash' '#!${lib.getExe pkgs.bash}' \
        --replace-fail 'format!(":.:{}:/bin:/usr/bin", tool.display())' 'format!(":.:{}:${lib.getBin pkgs.coreutils}/bin:${lib.getBin pkgs.gnugrep}/bin:/bin:/usr/bin", tool.display())'
    '';
    preBuild = ''
      mkdir -p launcher/dist
      cp -r ${frontend}/dist/. launcher/dist/
    '';
    postInstall = ''
      mkdir -p "$out/libexec/vodka"
      mv "$out/bin/larp-launcher" "$out/libexec/vodka/vodka-launcher"
      rmdir "$out/bin" 2>/dev/null || true
    '';
  };

  xwinCache = pkgs.stdenvNoCC.mkDerivation {
    pname = "cargo-xwin-cache";
    version = "17";
    nativeBuildInputs = [
      pkgs.cargo
      pkgs.cargo-xwin
      pkgs.cacert
    ];
    buildCommand = ''
      export HOME="$TMPDIR"
      export XWIN_CACHE_DIR="$TMPDIR/cache"
      cargo xwin cache xwin
      mkdir -p "$out"
      cp -a "$TMPDIR/cache/xwin" "$out/xwin"
    '';
    outputHashMode = "recursive";
    outputHashAlgo = "sha256";
    outputHash = "sha256-K9Ld2c5ktBjRS8SPkuk2mqLpHyzT4SWKfqxnRfBxA9I=";
  };

  runtime = pkgs.stdenv.mkDerivation {
    pname = "vodka-runtime";
    inherit version;
    src = runtimeSrc;
    nativeBuildInputs = [
      rustToolchain
      pkgs.rustPlatform.cargoSetupHook
      pkgs.cargo-xwin
      pkgs.llvmPackages.clang-unwrapped
      pkgs.llvmPackages.llvm
      pkgs.llvmPackages.lld
      pkgs.directx-shader-compiler
    ];
    cargoDeps = pkgs.rustPlatform.importCargoLock {
      lockFile = ../Cargo.lock;
    };
    env = {
      VODKA_BUILD_ID = buildId;
      VODKA_SOURCE_COMMIT = sourceCommit;
      XWIN_ACCEPT_LICENSE = "1";
      DXC = lib.getExe' pkgs.directx-shader-compiler "dxc";
      RUSTFLAGS = "-C target-cpu=x86-64-v3";
    };
    buildPhase = ''
      runHook preBuild
      export CARGO_HOME="$TMPDIR/cargo-home"
      mkdir -p "$TMPDIR/xwin-cache"
      cp -a ${xwinCache}/xwin "$TMPDIR/xwin-cache/xwin"
      chmod u+w "$TMPDIR/xwin-cache" "$TMPDIR/xwin-cache/xwin"
      export XWIN_CACHE_DIR="$TMPDIR/xwin-cache"
      cargo xwin build \
        --locked \
        --offline \
        --release \
        --target x86_64-pc-windows-msvc \
        -p larp \
        -j "$NIX_BUILD_CORES"
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      mkdir -p "$out/bin" "$out/share/vodka"
      install -m755 target/x86_64-pc-windows-msvc/release/vodka.exe "$out/bin/vodka.exe"
      cp -r target/shader-replace "$out/share/vodka/shader-replace"
      retired=$(sed -n '/const RETIRED:/,/];/p' crates/larp-gpu/src/retired_shaders.rs \
        | sed -n 's/^[[:space:]]*"\(.*\)",$/\1/p')
      for stem in $retired; do
        rm -f "$out/share/vodka/shader-replace/$stem".*
      done
      runHook postInstall
    '';
    meta = {
      description = "Cross-compiled Windows runtime and shader replacements for VODKA";
      homepage = "https://github.com/skuza-oss/vodka";
      license = lib.licenses.gpl3Plus;
      platforms = [ "x86_64-linux" ];
    };
  };

  vodkaPortable = pkgs.stdenvNoCC.mkDerivation {
    pname = "vodka-portable";
    inherit version;
    src = portableSrc;
    installPhase = ''
      runHook preInstall
      mkdir -p "$out"/{linux,scripts,licenses,shader-replace}
      install -m755 ${runtime}/bin/vodka.exe "$out/vodka.exe"
      install -m755 ${launcher}/libexec/vodka/vodka-launcher "$out/vodka-launcher"
      cp -r ${runtime}/share/vodka/shader-replace/. "$out/shader-replace/"
      install -m755 linux/common.sh linux/run.sh linux/setup.sh "$out/linux/"
      install -m644 linux/README.md "$out/linux/"
      install -m644 scripts/get-runtimes.ps1 "$out/scripts/"
      install -m644 crates/larp-gpu/d3d12ma/LICENSE.txt "$out/licenses/D3D12MA-LICENSE.txt"
      install -m644 crates/larp-gpu/d3d12ma/NOTICES.txt "$out/licenses/D3D12MA-NOTICES.txt"
      install -m644 crates/larp-ultrawide/CREDITS.txt "$out/licenses/VI-Ultrawide-CREDITS.txt"
      install -m644 LICENSE README.md CHANGELOG.md "$out/"
      runHook postInstall
    '';
    meta = {
      description = "VODKA portable layout: Windows runtime, compiled shader replacements and native Linux launcher";
      homepage = "https://github.com/skuza-oss/vodka";
      changelog = "https://github.com/skuza-oss/vodka/blob/main/CHANGELOG.md";
      license = lib.licenses.gpl3Plus;
      platforms = [ "x86_64-linux" ];
    };
  };

  portableRevision = builtins.hashString "sha256" (toString vodkaPortable);

  wrapper = pkgs.writeShellApplication {
    name = "vodka";
    runtimeInputs = [ pkgs.coreutils ];
    text = ''
      template="${vodkaPortable}"
      revision="${portableRevision}"
      data_home="''${XDG_DATA_HOME:-$HOME/.local/share}"
      root="''${VODKA_NIX_INSTALL_DIR:-$data_home/vodka/install}"
      if [[ "$root" != /* ]]; then
        echo "VODKA install directory must be absolute: $root" >&2
        exit 1
      fi
      if [[ ! -f "$root/.nix-revision" || "$(cat "$root/.nix-revision")" != "$revision" ]]; then
        mkdir -p "$root"
        chmod -R u+w "$root"
        rm -rf "$root/shader-replace"
        cp -rf --preserve=mode "$template"/. "$root"/
        chmod -R u+w "$root"
        printf '%s\n' "$revision" > "$root/.nix-revision"
      fi
      exec "$root/vodka-launcher" "$@"
    '';
  };

  vodka = pkgs.stdenvNoCC.mkDerivation {
    pname = "vodka";
    inherit version;
    dontUnpack = true;
    nativeBuildInputs = [ pkgs.wrapGAppsHook3 ];
    buildInputs = [
      pkgs.gtk3
      pkgs.webkitgtk_4_1
      pkgs.libsoup_3
      pkgs.libayatana-appindicator
      pkgs.glib-networking
      pkgs.librsvg
      pkgs.gdk-pixbuf
      pkgs.gsettings-desktop-schemas
    ];
    installPhase = ''
      runHook preInstall
      install -Dm755 ${wrapper}/bin/vodka "$out/bin/vodka"
      runHook postInstall
    '';
    preFixup = ''
      gappsWrapperArgs+=(--prefix PATH : ${lib.makeBinPath runtimeTools})
    '';
    meta = {
      description = "VODKA — Windows D3D12 Xbox Series compatibility layer and desktop launcher";
      longDescription = ''
        VODKA runs a supported Xbox Series title on Linux through Wine, Proton
        or umu-launcher with vkd3d-proton, together with its native Linux Tauri
        launcher. Game files and optional GPU runtimes are not bundled.
      '';
      homepage = "https://github.com/skuza-oss/vodka";
      changelog = "https://github.com/skuza-oss/vodka/blob/main/CHANGELOG.md";
      license = lib.licenses.gpl3Plus;
      mainProgram = "vodka";
      platforms = [ "x86_64-linux" ];
    };
  };

  devShell = pkgs.mkShell {
    name = "vodka";
    inputsFrom = [ launcher ];
    packages = [
      rustToolchain
      pkgs.cargo-xwin
      pkgs.xwin
      pkgs.llvmPackages.clang-unwrapped
      pkgs.llvmPackages.llvm
      pkgs.llvmPackages.lld
      pkgs.directx-shader-compiler
      pkgs.nodejs_24
      pkgs.pnpm_11
      pkgs.python3
      pkgs.shellcheck
    ]
    ++ runtimeTools;
    env = {
      VODKA_BUILD_ID = "dev";
      VODKA_SOURCE_COMMIT = "dev";
    };
    shellHook = ''
      export DXC="${lib.getExe' pkgs.directx-shader-compiler "dxc"}"
      export RUSTFLAGS="''${RUSTFLAGS:--C target-cpu=x86-64-v3}"
    '';
  };
in
{
  packages = {
    default = vodka;
    inherit vodka;
    vodka-portable = vodkaPortable;
    vodka-runtime = runtime;
  };
  apps = {
    default = {
      type = "app";
      program = lib.getExe vodka;
      meta.description = "Run the VODKA launcher";
    };
    vodka = {
      type = "app";
      program = lib.getExe vodka;
      meta.description = "Run the VODKA launcher";
    };
  };
  devShell = devShell;
  checks = {
    default = vodka;
    inherit vodka;
    vodka-portable = vodkaPortable;
    vodka-runtime = runtime;
  };
  formatter = pkgs.nixfmt;
}
