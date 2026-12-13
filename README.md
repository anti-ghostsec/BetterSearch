# BetterSearch

A desktop search for booru image sites, with proper boolean searches and **links**: named groups of tags on a post (`relation: rabbit · eat · carrot`) that you can search for. Written in Rust with [egui](https://github.com/emilk/egui).

```bash
cargo run --release -p bettersearch
```

There is also an Android app built on the same engine; its APK is attached to each [release](https://github.com/anti-ghostsec/BetterSearch/releases). See [docs/ANDROID.md](docs/ANDROID.md).

It starts on e926 with only Safe ticked. Other sites and ratings are in the two menus in the top bar.

## What it does

- Searches e621/e926, Danbooru, Gelbooru, Safebooru, yande.re, Konachan and more, alone or mixed
- Boolean searches with groups, wildcards and metatags: `(fox | wolf) -(sketch | comic) score:>100`
- Your own tag groups (`@animal`) and links between tags (`relation[rabbit eat]`)
- Favourites, saved searches and a tags panel
- An optional Guide that suggests searches from your tags

## Searching

| Write | Finds |
| --- | --- |
| `fox wolf` | both tags |
| `-sketch` | without this tag |
| `fox \| wolf` | either |
| `fox*` | wildcard |
| `@animal` | any tag in your group `animal` |
| `relation[rabbit eat]` | a `relation` link holding both |

## Privacy

Everything it keeps (logins, history, links, favourites) is in one file encrypted with your PIN (Argon2id and XChaCha20-Poly1305). It is only ever decrypted into memory, and thumbnails never touch the disk.

[docs/DETAILS.md](docs/DETAILS.md) covers every site, the search syntax, links, the local API and how to add a site.

## License

MIT
