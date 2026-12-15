# capsule

[English](README.md)・日本語

macOS と Linux で動作する Rust 製の非同期 zsh プロンプトです。対話シェルごとに専用の worker プロセスを 1 つ持ち、Git や外部コマンドの実行中もキー入力を止めません。

<p align="center">
  <img src="assets/vhs/readme-prompt.gif" alt="capsule プロンプトデモ">
</p>

## 特徴

- **入力を止めず、ちらつかない。** ディレクトリ・export 環境変数・設定・`.git/HEAD` が変化したときは、外部コマンドの完了を待たずに新しいブランチ名やファイル・環境変数の値を即座に表示します。コンテキストが変わらない通常のコマンド実行では、新しい結果が揃うまで前回の Git 状態とツール表示を維持し、揃った時点で一括置換します。
- **専用モジュールを持たない設定駆動。** 言語やクラウドごとの組み込みモジュールはありません。Node や AWS などの表示は、環境変数・プロジェクト内ファイル・コマンド出力を読む数行の TOML で定義します。
- **zsh 専用設計。** 対象シェルを zsh に絞ることで、複数シェル共通化の妥協をせず ZLE（`zle -F`、`reset-prompt`、vi キーマップ通知）と直接統合しています。
- **表示データをコードとして評価させない。** ブランチ名・ファイル内容・コマンド出力はサニタイズとクォートを経てリテラル表示され、`PROMPT_SUBST` の有効・無効を問わずプロンプト展開やシェル実行を引き起こしません（[実行時境界](docs/threat-model.md)）。

## 計測結果

追跡ファイル 50,000・変更 200・未追跡 200・追加 export 変数 100 個の Git リポジトリで、外部からブランチを切り替えた直後に空行で Enter を押した際のレイテンシです。両ツールとも既定設定で、GitHub-hosted runner 上で交互に 50 回計測した p50 / p90 を示します。

<p align="center">
  <img src="assets/benchmarks/prompt-latency.svg" alt="Linux と macOS の GitHub-hosted runner でのプロンプト遅延チャート。capsule は入力再開まで 1.2〜2.5 ms、新ブランチ表示まで 1.5〜3.4 ms、starship は 70〜217 ms。">
</p>

| Runner | ツール | 入力再開まで (p50 / p90) | 新ブランチ表示まで (p50 / p90) |
|---|---|---|---|
| ubuntu-latest（Intel Xeon 6973P-C、4 vCPU） | capsule (`91a80b5`) | 1.2 / 1.4 ms | 1.5 / 1.7 ms |
| | starship 1.26.0 | 70.1 / 78.0 ms | 70.0 / 77.9 ms |
| macos-latest（Apple M1 VM、3 vCPU） | capsule (`91a80b5`) | 2.5 / 5.7 ms | 3.4 / 6.1 ms |
| | starship 1.26.0 | 216.8 / 320.2 ms | 216.7 / 320.2 ms |

「入力再開まで」は ZLE が再びキー入力を受け付けるまでの時間（素の zsh プロンプトは 0.4〜0.8 ms）、「新ブランチ表示まで」は切り替わったブランチ名が画面に出るまでの時間です。Capsule は `git status`（この実行では単体で Linux 35.2 ms / macOS 180.1 ms）の完了を待たずに `.git/HEAD` からブランチ名を先に描画します。同一 CI 実行内での相対比較であり、詳細は[全計測データ](docs/benchmarks/2026-12-15-91a80b5.md)と[計測方法](docs/benchmarking.md)を参照してください。

## レイアウト

```text
<directory> on <git branch> [indicators] via <module> took <duration>
<line2 modules> at <optional time> ❯
```

2 行目のプロンプト文字は直前コマンドの終了ステータスに応じて色が変わります。vi の `vicmd` モードでは `❮` になります。

## インストール

macOS または Linux の `zsh` が必要です。作業ツリーの変更インジケータを表示するには、絶対パス要素の `PATH` 上に `git` を配置してください。

```sh
brew install shuymn/tap/capsule
# または
mise use -g github:shuymn/capsule
```

`.zshrc` に追加します。

```zsh
eval "$(capsule init zsh)"
```

0.x（共有 daemon 方式）から移行する場合は[移行ガイド](docs/migration.md)を参照してください。

### Nix

```sh
nix profile install github:shuymn/capsule
```

Home Manager（`homeManagerModules.default`）、NixOS（`nixosModules.default`）、nix-darwin（`darwinModules.default`）では宣言的モジュールを利用できます。

```nix
# flake input: inputs.capsule.url = "github:shuymn/capsule";
{
  imports = [ inputs.capsule.homeManagerModules.default ];
  programs.capsule.enable = true;
}
```

zsh 初期化を有効にするレイヤは 1 つだけにしてください。`.zshrc` 側で手動初期化する場合は `programs.capsule.enableZshIntegration = false` を指定します。

## 設定

設定ファイルなしでもそのまま動作します。カスタマイズする場合は `capsule preset` で[設定例](examples/config.toml)を出力し、必要な部分だけ `~/.config/capsule/config.toml`（または `$XDG_CONFIG_HOME/capsule/config.toml`）に保存してください。

```toml
schema_version = 2

[[module]]
name = "node"
when.files = ["package.json"]
format = "v{version}"
connector = "via"

[module.values]
version = [{ command = ["node", "--version"], regex = 'v?(\d[\d.]*)' }]
```

値のフォールバック規則・テンプレート記法・調停（arbitration）・自動再読み込みの仕様は[設定リファレンス](docs/extending.md)を参照してください。

## 開発

stable Rust（`rustup`）、`mise`（`mise install` で `uv` と `lefthook` を導入）、`zsh`、`git` を使用します。詳細は [AGENTS.md](AGENTS.md)、[architecture.md](docs/architecture.md)、[tooling.md](docs/tooling.md)、[releasing.md](docs/releasing.md) を参照してください。
