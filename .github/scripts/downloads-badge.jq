# The README's downloads badge, from every page of the releases list (jq -s -f). GitHub's own total also counts updates.
# The in-app updater fetches a file's .sha256 with it and people rarely do, so the difference is the downloads by hand.
# 600: versions up to 0.22.0 updated without fetching the .sha256, and were downloaded about 600 times in all.
# 0.85: an assumed share left after repeat downloads, bots and canceled updates. GitHub publishes nothing to measure it.
[ .[][] | select(.tag_name | startswith("v")) | .assets
  | (map({(.name): .download_count}) | add // {}) as $n
  | .[] | select(.name | test("\\.(zip|exe)$"))
  | [.download_count - ($n[.name + ".sha256"] // 0), 0] | max ]
| ((add // 0) - 600) * 0.85 / 100 | floor
| if . < 1 then error("no download counts") else . end
| {schemaVersion: 1, label: "downloads without updates", message: "~\(. / 10)k", color: "111111"}
