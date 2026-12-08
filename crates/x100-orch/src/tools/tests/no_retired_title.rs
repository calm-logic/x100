use super::super::Tool;
use super::super::schema::schema;

#[test]
fn no_tool_name_description_or_schema_says_the_retired_title() {
    for tool in Tool::ALL {
        let text = format!("{} {} {}", tool.name(), tool.description(), schema(tool));
        assert!(
            !text
                .to_lowercase()
                .contains(x100_core::testing::RETIRED_TITLE),
            "`{}` says the retired title to an agent",
            tool.name()
        );
    }
}
