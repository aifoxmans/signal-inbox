#[tokio::main]
async fn main() {
    if let Err(e) = signal_inbox::run().await {
        eprintln!("fatal: {e}");
        std::process::exit(1);
    }
}
