use super::super::Tool;
use super::super::schema::schema;

#[test]
fn no_tool_name_description_or_schema_says_chief() {
    for tool in Tool::ALL {
        let text = format!("{} {} {}", tool.name(), tool.description(), schema(tool));
        assert!(
            !text.to_lowercase().contains("chief"),
            "`{}` says chief to an agent",
            tool.name()
        );
    }
}
