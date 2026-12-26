# shelf

手元のフォルダに置いた画像を，ブラウザで読むための個人用ビューアです．いまは試作（1 段階目）で，Mac の中だけで動きます．

## 必要なもの

- Rust（stable 1.89 以降）
- Node.js 24 以降と pnpm

## 起動

```sh
pnpm install --frozen-lockfile
pnpm run build
node tools/make-sample.mjs local/library
cargo run -- --library local/library --data local/data --no-auth
```

<http://127.0.0.1:4870> を開きます．終了は Ctrl+C です．

3 行目は，ページ番号だけを描いた試用データを作ります．自分のフォルダを使うときは省き，`--library` にそのフォルダを指定してください．`web/src` を変えたときは，`pnpm run build` からやり直します．

| 引数 | 内容 |
|---|---|
| `--library` | 蔵書フォルダ．読むだけで，何も書き込みません |
| `--data` | 索引と読んだ位置の保存先．蔵書の外に置きます．なければ作ります |
| `--no-auth` | 認証なしで動かします．認証は未実装なので，いまは必須です |
| `--listen` | 待ち受け先．既定は `127.0.0.1:4870` で，変えられるのはポートだけです |

## 蔵書の置き方

- 画像を直接入れたフォルダ 1 つが 1 作品です．入れ子は 8 階層まで読みます．
- 対応する形式は JPEG，PNG，WebP，GIF です．拡張子ではなく中身で判定します．
- ページは名前の自然順です（`2` は `10` の前）．
- 60 秒以内に変わったフォルダは，コピー中とみなして見送り，後で自動的に取り込みます．
- フォルダの名前や場所を変えても，読んだ位置を引き継ぎます．ただし，同時に中身も変えると別の作品になります．

スキャンは，起動時，10 分ごと，「再スキャン」を押したときに行います．

## キー操作

| キー | 動作 |
|---|---|
| `←` `→` | めくる（右綴じでは `←` が次） |
| `Space` / `Shift+Space` | 次 / 前 |
| `Home` / `End` | 最初 / 最後 |
| `D` | 綴じ方向の切り替え（作品ごとに保存） |
| `F` | 全画面 |
| `Esc` | 一覧へ戻る |

## テスト

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
pnpm run check
pnpm test
```

Rust のビルドは `web/dist` を取り込むので，先に `pnpm run build` が必要です．
