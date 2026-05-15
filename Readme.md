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
