use harn::{
    agent::{Agent, AgentEvent},
    config::Config,
    provider::{Event, from_model_ref},
    tools::default_tools,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let model = "anthropic/claude-sonnet-5-5".parse()?;
    let provider = from_model_ref(&model, &Config::load()?)?;
    let mut agent = Agent::new(provider, model, default_tools(), std::env::current_dir()?);
    agent.prompt("Explain this project", &mut |event| {
        if let AgentEvent::Provider(Event::TextDelta(text)) = event {
            print!("{text}");
        }
    })?;
    Ok(())
}
