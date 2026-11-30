use clap::Parser;

#[derive(Parser)]
struct Cli {
    #[arg(long)]
    model: String,
    #[arg(long)]
    base: String,
}

fn main() -> display_monitor::Result<()> {
    let args = Cli::parse();
    print!(
        "{}",
        display_monitor::execution::model_config(&args.model, &args.base)?
    );
    Ok(())
}
