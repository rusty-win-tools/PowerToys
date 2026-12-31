use super::{field, files, requested};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rusty_powertoys_engine::tools::{self, Field, Input, Preview, Tool};
use serde_json::{Value, json};

fn tool(request: &Value) -> Result<&'static Tool> {
    let id = field(request, "id")?;
    tools::catalog()
        .find_map(|(_, tool)| (tool.id == id).then_some(tool))
        .context("Choose a developer tool.")
}

fn definition(tool: &Tool) -> Value {
    let fields = tool
        .fields
        .iter()
        .map(|field| match field {
            Field::Choice(name, options) => json!({"kind":"choice","name":name,"values":options}),
            Field::Value(name, value) => json!({"kind":"text","name":name,"value":value}),
            Field::Flag(name, value) => json!({"kind":"flag","name":name,"value":value}),
        })
        .collect::<Vec<_>>();
    json!({"name":tool.name,"help":tool.help,"fields":fields,"pair":tool.pair.map(|p|p.0),
        "text":tool.input!=Input::None,"file":tool.input==Input::TextOrFile,"sample":tool.sample,
        "sample2":tool.pair.map_or("",|p|p.1)})
}

fn run(request: &Value) -> Result<tools::Output> {
    requested(request)?;
    let tool = tool(request)?;
    let options: Vec<String> = serde_json::from_value(request["options"].clone())?;
    ensure!(
        options.len() == tool.fields.len(),
        "Check the tool's options."
    );
    for (field, value) in tool.fields.iter().zip(&options) {
        match field {
            Field::Choice(_, items) => {
                ensure!(items.contains(&value.as_str()), "Choose a listed option.")
            }
            Field::Flag(_, _) => ensure!(
                matches!(value.as_str(), "true" | "false"),
                "Check the option switches."
            ),
            _ => {}
        }
    }
    let mut data = tools::Request {
        text: field(request, "text")?.into(),
        second: field(request, "second")?.into(),
        options,
        ..Default::default()
    };
    if request["useFile"] == true {
        ensure!(
            tool.input == Input::TextOrFile,
            "Choose a tool supporting raw files."
        );
        let path = files::paths(request, 1, false)?.remove(0);
        let bytes = files::read(&path, tools::FILE_LIMIT)?;
        data.text.clear();
        data.file = Some(tools::FileInput {
            name: path
                .file_name()
                .context("Missing name.")?
                .to_string_lossy()
                .into(),
            data: bytes.into(),
        });
    }
    tool.run(&data).map_err(anyhow::Error::msg)
}

#[derive(Default)]
pub struct Bench {
    result: Option<tools::Output>,
    ticket: u64,
}

impl Bench {
    pub fn handle(&mut self, op: &str, request: &Value) -> Result<Value> {
        match op{
            "dev.catalog"=>Ok(json!(tools::catalog().map(|(group,tool)|json!({
                "group":tools::NAV[group].1,"id":tool.id,"name":tool.name,"tags":tool.tags,"help":tool.help
            })).collect::<Vec<_>>())),
            "dev.definition"=>Ok(definition(tool(request)?)),
            "dev.read"=>Ok(json!(files::text_file(&files::paths(request,1,false)?[0],tools::EDIT_LIMIT)?)),
            "dev.run"=>{
                self.result=None;
                self.ticket+=1;
                let result=run(request)?;
                let end=result.text.floor_char_boundary(result.text.len().min(256*1024));
                let swatches=match &result.preview{
                    Some(Preview::Contrast{fg,bg})=>vec![*fg,*bg],
                    Some(Preview::Colors(colors)|Preview::Gradient{colors,..})=>colors.clone(),
                    _=>vec![]
                };
                let reply=json!({"ticket":self.ticket,"text":&result.text[..end],"truncated":result.text.len()!=end,
                    "size":result.size(),"extension":result.extension,"binary":result.binary.is_some(),
                    "colors":swatches,"png":result.png.as_ref().map(|bytes|STANDARD.encode(bytes))});
                self.result=Some(result);
                Ok(reply)
            }
            "dev.export"=>{
                let output=self.result.as_ref().context("Run the tool first.")?;
                ensure!(request["ticket"]==self.ticket,"The result changed. Run again.");
                if request["png"]==true {
                    files::write_new(request,output.png.as_deref().context("No PNG to save.")?,&["png"])
                }else{
                    files::write_new(request,output.binary.as_deref().unwrap_or(output.text.as_bytes()),&[output.extension])
                }
            }
            "dev.clear"=>{self.result=None;Ok(json!(true))}
            _=>bail!("Unknown developer command."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dynamic_tool_fields_are_validated_and_outputs_are_versioned() -> Result<()> {
        let mut bench = Bench::default();
        let mut request =
            json!({"id":"json","text":"{\"a\":1}","second":"","options":[],"requested":true});
        let json_tool = tool(&request)?;
        request["options"] = json!(json_tool.request(false).options);
        let result = bench.handle("dev.run", &request)?;
        assert!(result["text"].as_str().unwrap().contains("\"a\""));
        assert!(bench.handle("dev.export", &json!({"ticket":0})).is_err());
        request["options"] = json!(vec!["invalid"; json_tool.fields.len() + 1]);
        assert!(bench.handle("dev.run", &request).is_err());
        assert!(bench.result.is_none());
        Ok(())
    }
}
