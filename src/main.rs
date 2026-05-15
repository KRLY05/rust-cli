// 1. IMPORTS & CLI CONFIGURATION

use chrono::DateTime;
use clap::Parser;
use pager::Pager;
use polars::prelude::*;
use reqwest::blocking::Client;
use serde::Deserialize;
use std::env;

/// The `#[derive(Parser)]` macro automatically generates code to parse
/// command-line arguments into this `Args` struct. It saves us from writing
/// boilerplate parsing logic.
#[derive(Parser, Debug)]
#[command(author, version, about = "Fetch merged PR metrics from GitHub")]
struct Args {
    #[arg(short, long)]
    org: String,

    #[arg(short, long)]
    repo: String,

    /// Filter by author login (can be specified multiple times or as comma-separated)
    #[arg(short, long, value_delimiter = ',')]
    authors: Vec<String>,

    /// Filter PRs created after this date (YYYY-MM-DD)
    #[arg(long)]
    from: Option<String>,

    /// Filter PRs created before this date (YYYY-MM-DD)
    #[arg(long)]
    till: Option<String>,
}

// 2. DATA STRUCTURES (GraphQL Responses)

/// `Deserialize` tells the `serde` crate how to map JSON into this Rust struct.
/// `rename_all = "camelCase"` is a crucial detail: GitHub APIs return fields
/// in camelCase (like `pageInfo`), but Rust conventions use snake_case (like `page_info`).
/// This attribute tells Serde to automatically convert between the two.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct PullRequests {
    nodes: Vec<PRNode>,
    page_info: PageInfo,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct PRNode {
    number: u32,
    author: Option<Author>,
    created_at: String,
    merged_at: String,
    additions: u32,
    deletions: u32,
    comments: Count,
}

#[derive(Deserialize, Debug)]
struct Author {
    login: String,
}
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Count {
    total_count: u32,
}

// 3. CORE LOGIC (Data Processing & API)

/// Converts a standard Rust `Vec` of `PRNode` objects into a Polars `DataFrame`.
///
/// Polars DataFrames are highly optimized tabular data structures (like Excel or Pandas),
/// built using individual "Series" (columns) which are internally called `ChunkedArray`s.
fn prs_to_dataframe(nodes: Vec<PRNode>) -> Result<DataFrame, PolarsError> {
    // We map over our standard Rust collection and collect the data into Polars'
    // specific optimized memory layouts (`Int32Chunked`, `StringChunked`, etc.).
    let numbers: Int32Chunked = nodes.iter().map(|n| Some(n.number as i32)).collect();
    let authors: StringChunked = nodes
        .iter()
        .map(|n| {
            // Because `author` is an Option (some PRs might have deleted authors),
            // we safely unwrap it or default to "Unknown" to prevent crashes.
            Some(
                n.author
                    .as_ref()
                    .map(|a| a.login.as_str())
                    .unwrap_or("Unknown"),
            )
        })
        .collect();
    let additions: Int32Chunked = nodes.iter().map(|n| Some(n.additions as i32)).collect();
    let deletions: Int32Chunked = nodes.iter().map(|n| Some(n.deletions as i32)).collect();
    let comments: Int32Chunked = nodes
        .iter()
        .map(|n| Some(n.comments.total_count as i32))
        .collect();

    // Parse timestamps into actual DateTimes
    let created_at_vals: Int64Chunked = nodes
        .iter()
        .map(|n| {
            DateTime::parse_from_rfc3339(&n.created_at)
                .map(|dt| dt.timestamp_millis())
                .ok()
        })
        .collect();
    let created_at = created_at_vals
        .into_datetime(TimeUnit::Milliseconds, None)
        .into_series();

    let merged_at_vals: Int64Chunked = nodes
        .iter()
        .map(|n| {
            DateTime::parse_from_rfc3339(&n.merged_at)
                .map(|dt| dt.timestamp_millis())
                .ok()
        })
        .collect();
    let merged_at = merged_at_vals
        .into_datetime(TimeUnit::Milliseconds, None)
        .into_series();

    // Finally, we bundle our columns into a new DataFrame.
    // Notice we pass string literals directly instead of `.into()`, as Polars expects it.
    DataFrame::new(vec![
        Series::new("number", numbers),
        Series::new("author", authors),
        Series::new("additions", additions),
        Series::new("deletions", deletions),
        Series::new("comments", comments),
        Series::new("created_at", created_at),
        Series::new("merged_at", merged_at),
    ])
}

/// Runs the actual analytics logic on the DataFrame.
///
/// We use `df.lazy()` to convert the eager DataFrame into a `LazyFrame`.
/// Lazy evaluation allows Polars' query engine to optimize the entire chain of
/// operations before executing them, making it incredibly fast for large datasets.
fn run_analytics(df: DataFrame) -> PolarsResult<DataFrame> {
    df.lazy()
        // 1. Calculate time till merged in milliseconds
        .with_column(
            (col("merged_at") - col("created_at"))
                .cast(DataType::Int64)
                .fill_null(0)
                .alias("merge_time_ms"),
        )
        // Convert to minutes
        .with_column((col("merge_time_ms") / lit(60_000)).alias("merge_time_mins"))
        // 2. Group by author and aggregate metrics
        .group_by([col("author")])
        .agg([
            col("number").count().alias("total_prs"),
            col("merge_time_mins").mean().alias("avg_merge_mins"),
            col("additions").mean().alias("avg_add"),
            col("deletions").mean().alias("avg_del"),
            col("comments").mean().alias("avg_comments"),
        ])
        .with_column(
            ((col("avg_merge_mins").cast(DataType::Int64) / lit(1440)).cast(DataType::String)
                + lit(" days ")
                + ((col("avg_merge_mins").cast(DataType::Int64) % lit(1440)) / lit(60))
                    .cast(DataType::String)
                + lit(" hours"))
            .alias("avg_merge_time"),
        )
        .drop(["avg_merge_mins"])
        .select([
            col("author"),
            col("avg_merge_time"),
            col("total_prs"),
            col("avg_add"),
            col("avg_del"),
            col("avg_comments"),
        ])
        .collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    Pager::with_pager("less -R").setup();
    let args = Args::parse();

    // Get token from Environment Variable
    let token = env::var("GITHUB_TOKEN").expect("Environment variable GITHUB_TOKEN must be set");
    let client = Client::new();

    let mut search_parts = Vec::new();

    if !args.authors.is_empty() {
        let authors_part = args
            .authors
            .iter()
            .map(|a| format!("author:{}", a.trim_start_matches('@').trim()))
            .collect::<Vec<_>>()
            .join(" "); // GitHub implicitly ORs identical qualifiers

        search_parts.push(authors_part);
    }

    search_parts.push(format!("repo:{}/{}", args.org, args.repo));
    search_parts.push("is:pr".to_string());
    search_parts.push("is:merged".to_string());

    match (&args.from, &args.till) {
        (Some(f), Some(t)) => search_parts.push(format!("created:{}..{}", f, t)),
        (Some(f), None) => search_parts.push(format!("created:>={}", f)),
        (None, Some(t)) => search_parts.push(format!("created:<={}", t)),
        _ => {}
    }

    let search_query = search_parts.join(" ");

    // The raw GraphQL query string. The Search API is extremely powerful and efficient
    // because it handles all filtering (authors, dates, state) on GitHub's servers,
    // dramatically reducing the amount of data we need to download and process.
    let query = r#"
    query($search_query: String!, $cursor: String) {
      search(query: $search_query, type: ISSUE, first: 100, after: $cursor) {
        pageInfo {
          hasNextPage
          endCursor
        }
        nodes {
          ... on PullRequest {
            number
            author { login }
            createdAt
            mergedAt
            additions
            deletions
            comments { totalCount }
          }
        }
      }
    }"#;

    let mut all_nodes = Vec::new();
    let mut cursor: Option<String> = None;

    println!("Searching PRs with query: \"{}\"...", search_query);

    loop {
        let response_raw = client
            .post("https://api.github.com/graphql")
            .header("Authorization", format!("bearer {}", token))
            .header("User-Agent", "rust-cli-app")
            .json(&serde_json::json!({
                "query": query,
                "variables": { "search_query": search_query, "cursor": cursor }
            }))
            .send()?;

        if !response_raw.status().is_success() {
            let status = response_raw.status();
            let body = response_raw
                .text()
                .unwrap_or_else(|_| "Could not read response body".to_string());
            return Err(format!("GitHub API Error ({}): {}", status, body).into());
        }

        let response: serde_json::Value = response_raw.json()?;

        // Handle potential GraphQL errors
        if let Some(errors) = response.get("errors") {
            return Err(format!("GraphQL Error: {}", errors).into());
        }

        let data = response
            .get("data")
            .and_then(|d| d.get("search"))
            .ok_or("Failed to parse search results from GitHub response")?;

        let gql_response: PullRequests = serde_json::from_value(data.clone())?;

        all_nodes.extend(gql_response.nodes);

        print!("\r   Fetched {} matching PRs...", all_nodes.len());
        use std::io::{self, Write};
        io::stdout().flush()?;

        if !gql_response.page_info.has_next_page || all_nodes.len() >= 1000 {
            if gql_response.page_info.has_next_page {
                println!("\nReached safety cap of 1000 PRs.");
            } else {
                println!("\nSearch completed.");
            }
            break;
        }
        cursor = gql_response.page_info.end_cursor;
    }

    if all_nodes.is_empty() {
        println!("No matching PRs found.");
        return Ok(());
    }

    // 4. Convert API results to Polars DataFrame.
    // The `map_err` closure allows us to transform Polars-specific errors into our
    // generic `Box<dyn Error>` return type so the program can exit gracefully with a message.
    let df =
        prs_to_dataframe(all_nodes).map_err(|e| format!("DataFrame conversion error: {}", e))?;

    // 5. Run Analytics
    let total_prs = df.height();
    let stats = run_analytics(df).map_err(|e| format!("Analytics error: {}", e))?;

    // 6. Print the results
    println!(
        "\nAnalytics for {}/{} ({} authors analyzed from {} total PRs)",
        args.org,
        args.repo,
        stats.height(),
        total_prs
    );
    println!("{:=<80}", "");

    // Sort by total_prs descending for better insights
    let stats_sorted = stats
        .lazy()
        .sort(
            ["total_prs"],
            SortMultipleOptions::default().with_order_descending(true),
        )
        .collect()?;

    // Configure Polars to show all rows in the pager (preventing default truncation).
    // `env::set_var` is marked unsafe in newer Rust versions because modifying the process
    // environment while multiple threads are running can cause data races. Since we are
    // doing this in a single-threaded CLI context, it is perfectly safe here.
    unsafe {
        env::set_var("POLARS_FMT_MAX_ROWS", "1000");
        env::set_var("POLARS_FMT_TABLE_HIDE_COLUMN_DATA_TYPES", "1");
    }

    println!("{}", stats_sorted);
    println!("{:=<80}\n", "");

    Ok(())
}
