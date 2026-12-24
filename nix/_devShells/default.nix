{
  pkgs,
}:

let
  inherit (pkgs.dprint-plugins)
    dprint-plugin-json
    dprint-plugin-toml
    ;

  dprintSettings = pkgs.writeText "dprint.json" (
    builtins.toJSON {
      includes = [
        "**/*.json"
        "**/*.jsonc"
        "**/*.toml"
      ];
      plugins = [
        "${dprint-plugin-json}/plugin.wasm"
        "${dprint-plugin-toml}/plugin.wasm"
      ];
    }
  );
in
pkgs.mkShell {
  buildInputs = with pkgs; [
    aws-lc
  ];

  packages = with pkgs; [
    cargo
    clippy
    dprint
    just
    just-lsp
    mcp-nixos
    nixd
    nixfmt
    nixfmt-tree
    pkg-config
    rom
    rust-analyzer
    rustc
    rustfmt
  ];

  shellHook = ''
    export AWS_LC_SYS_USE_SYSTEM=1

    ln -sfn ${dprintSettings} dprint.json
    ln -sfn "$PWD/.home/cache" "$HOME/.cache/comfyui-workflow-mcp"
    ln -sfn "$PWD/.home/config" "$HOME/.config/comfyui-workflow-mcp"
    ln -sfn "$PWD/.home/share" "$HOME/.local/share/comfyui-workflow-mcp"
    ln -sfn "$PWD/.home/state" "$HOME/.local/state/comfyui-workflow-mcp"
  '';
}
