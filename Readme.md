# rust-cli

project to learn rust and polars. 
it fetches merged pr metrics from github using graphql and does basic analytics (avg merge time, additions, deletions, comments count).

## how to run

1. get a github token and put it in your env or .env:
   ```bash
   export GITHUB_TOKEN=your_token_here
   ```

2. run it with cargo:
   ```bash
   cargo run -- --org <org> --repo <repo> [options]
   ```

3. install as binary:
   ```bash
   cargo install --path .
   ```

example:
```bash
cargo run -- -o rust-lang -r rust --from 2026-03-25 --till 2026-03-31
```

## options
- `--from` / `--till`: filter prs by creation date
- `--authors`: filter by specific authors (comma separated)
- tool uses `less` for the output


## example output

```bash
Searching PRs with query: "author:JonathanBrouwer author:RalfJung repo:rust-lang/rust is:pr is:merged created:2026-03-25..2026-03-31"...
^M   Fetched 17 matching PRs...
Search completed.

Analytics for rust-lang/rust (2 authors analyzed from 17 total PRs)
================================================================================
shape: (2, 6)
┌─────────────────┬─────────────────┬───────────┬────────────┬─────────┬──────────────┐
│ author          ┆ avg_merge_time  ┆ total_prs ┆ avg_add    ┆ avg_del ┆ avg_comments │
╞═════════════════╪═════════════════╪═══════════╪════════════╪═════════╪══════════════╡
│ JonathanBrouwer ┆ 0 days 5 hours  ┆ 9         ┆ 666.555556 ┆ 344.0   ┆ 8.333333     │
│ RalfJung        ┆ 5 days 22 hours ┆ 8         ┆ 218.75     ┆ 132.875 ┆ 8.5          │
└─────────────────┴─────────────────┴───────────┴────────────┴─────────┴──────────────┘
================================================================================
```
