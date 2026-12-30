use super::*;
use serde_json::json;

fn turn(name: &str, input: u64) -> TurnUsage {
    TurnUsage {
        model: name.parse().unwrap(),
        usage: Some(Usage {
            input,
            output: 100,
            cache_read: 20,
            cache_write: 10,
        }),
        timestamp: String::new(),
        long_write: false,
        reported_usd: None,
    }
}

#[test]
fn catalog_precedence_units_aliases_and_context_boundaries() {
    let mut prices = Prices::default();
    let models = &mut prices.catalog.models;
    catalog::models_dev(
        &json!({"openai":{"models":{
        "test":{"cost":{"input":2,"output":10,"cache_read":0.1,"cache_write":2.5,
            "tiers":[{"input":4,"output":15,"tier":{"type":"context","size":272000}}],
            "context_over_200k":{"input":999,"output":999}}},
        "old":{"cost":{"input":1,"output":1,"context_over_200k":{"input":3,"output":3}}},
        "missing":{} }}}),
        models,
        "models.dev",
    );
    catalog::merge_router(
        &[
            json!({"id":"openai/test","pricing":{"prompt":"0","completion":"0"}}),
            json!({"id":"openai/extra","pricing":{"prompt":"0.000002","completion":"0.000010",
            "input_cache_read":"0.0000001","input_cache_write":"0.0000025"}}),
            json!({"id":"openai/bad","pricing":{"prompt":"-1","completion":"-1"}}),
        ],
        models,
        "openrouter",
    );
    for name in [
        "openai/test",
        "chatgpt/test",
        "openrouter/openai/test",
        "openai/extra",
        "openrouter/openai/extra",
    ] {
        let (cost, source) = prices.estimate(&turn(name, 100)).unwrap();
        assert!((cost - 0.001227).abs() < 1e-12);
        assert_eq!(
            source,
            if name.contains("extra") {
                "openrouter"
            } else {
                "models.dev"
            }
        );
    }
    let base = prices.estimate(&turn("openai/test", 271970)).unwrap().0;
    let tier = prices.estimate(&turn("openai/test", 271971)).unwrap().0;
    assert!((base - 0.544967).abs() < 1e-12);
    assert!((tier - 1.089504).abs() < 1e-12);
    assert!(prices.estimate(&turn("openai/old", 199971)).unwrap().0 > 0.6);
    for name in ["openai/missing", "openai/bad"] {
        assert!(prices.estimate(&turn(name, 100)).is_none());
    }
    let mut long = turn("openai/test", 100);
    long.long_write = true;
    assert!((prices.estimate(&long).unwrap().0 - 0.001242).abs() < 1e-12);
}

#[test]
fn presets_find_their_catalog_and_the_window_is_the_input_limit() {
    let mut prices = Prices::default();
    let model = json!({"cost":{"input":1,"output":1},"limit":{"context":400000,"input":272000}});
    catalog::models_dev(
        &json!({"moonshotai":{"models":{"m":model}},"alibaba":{"models":{"m":model}},"zai":{"models":{"m":{"cost":{"input":1,"output":1},"limit":{"context":200000}}}}}),
        &mut prices.catalog.models,
        "models.dev",
    );
    for (name, window) in [("kimi/m", 272000), ("qwen/m", 272000), ("zai/m", 200000)] {
        assert!(prices.estimate(&turn(name, 100)).is_some(), "{name}");
        assert_eq!(prices.window(&name.parse().unwrap()), Some(window));
    }
}
