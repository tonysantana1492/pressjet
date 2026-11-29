use pressjet_engine::{Limits, Signer};
use serde_json::{Value, json};
use std::sync::Arc;

use super::files::{FILE_BUDGET, Outputs, Workspace};
use crate::{date_archival_layout, guide_section, guide_topics, template};

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

fn catalog(signing: bool) -> Value {
    let path =
        json!({"type":"string","minLength":1,"description":"File in the configured workspace"});
    let mut source = schema(json!({"document":path,"template":path,"data":path}), &[]);
    source["oneOf"] = json!([{"required":["document"],"maxProperties":1},{"required":["template","data"],"maxProperties":2}]);
    let mut tools = Vec::new();
    let mut add = |name, title, description, input, read_only| {
        tools.push(json!({
            "name":name,"title":title,"description":description,"inputSchema":input,
            "annotations":{"readOnlyHint":read_only,"destructiveHint":false,"openWorldHint":false}
        }))
    };
    add(
        "check_document",
        "Check document",
        "Validate a native JSON document or a v1 template and data. Return page count and the first three diagnostics.",
        source.clone(),
        true,
    );
    add(
        "render_document",
        "Render document",
        "Render a native JSON document or a v1 template and data to a new PDF file.",
        source,
        false,
    );
    add(
        "preview_pages",
        "Preview PDF pages",
        "Write PNG files for a range of pages in a workspace PDF. Defaults to the first page at 72 dpi.",
        schema(
            json!({
                "pdf":path,"firstPage":{"type":"integer","minimum":1},"count":{"type":"integer","minimum":1,"maximum":8},
                "scale":{"type":"number","exclusiveMinimum":0,"maximum":4}
            }),
            &["pdf"],
        ),
        false,
    );
    add(
        "merge_pdfs",
        "Merge PDFs",
        "Combine workspace PDFs in the given order into a new file.",
        schema(json!({"pdfs":{"type":"array","items":path,"minItems":1,"maxItems":32}}), &["pdfs"]),
        false,
    );
    if signing {
        add(
            "sign_pdf",
            "Sign PDF",
            "Create a signed copy using the configured local certificate.",
            schema(
                json!({
                    "pdf":path,"signature":schema(json!({"name":{"type":"string"},"reason":{"type":"string"},
                    "signingTime":{"type":"string","description":"ISO 8601 signing time with time zone"}}), &["name","reason","signingTime"])
                }),
                &["pdf", "signature"],
            ),
            false,
        );
    }
    add(
        "authoring_guide",
        "Authoring guide",
        "List authoring topics or read one section of the built-in guide.",
        schema(json!({"topic":{"enum":guide_topics()}}), &[]),
        true,
    );
    json!(tools)
}

pub(super) struct Tools {
    workspace: Workspace,
    signer: Option<Arc<Signer>>,
    pub catalog: Value,
}

impl Tools {
    pub fn new(workspace: Workspace, signer: Option<Arc<Signer>>) -> Self {
        let catalog = catalog(signer.is_some());
        Self { workspace, signer, catalog }
    }

    pub fn definition(&self, name: &str) -> Option<&Value> {
        self.catalog.as_array()?.iter().find(|tool| tool["name"] == name)
    }

    fn document(
        &self,
        args: &Value,
        remaining: &mut usize,
    ) -> Result<(Value, Option<Value>), String> {
        let mut read = |key: &str| -> Result<Value, String> {
            let name = args[key].as_str().ok_or("Expected a JSON file path")?;
            let bytes = self.workspace.read(name, remaining)?;
            serde_json::from_slice(&bytes).map_err(|e| {
                format!("Invalid JSON in {key} at line {}, column {}", e.line(), e.column())
            })
        };
        let (mut layout, fonts) =
            match (args.get("document"), args.get("template"), args.get("data")) {
                (Some(_), None, None) => {
                    let mut value = read("document")?;
                    if value.get("version").is_some() {
                        if value["version"].as_f64() != Some(1.0)
                            || value.get("layout").is_none()
                            || value.as_object().is_none_or(|v| {
                                v.keys()
                                    .any(|k| !matches!(k.as_str(), "version" | "layout" | "fonts"))
                            })
                        {
                            return Err(
                                "Expected a v1 layout request with optional embedded fonts".into(),
                            );
                        }
                        let fonts = value.get_mut("fonts").map(Value::take);
                        (value["layout"].take(), fonts)
                    } else {
                        (value, None)
                    }
                }
                (None, Some(_), Some(_)) => {
                    (pressjet_engine::expand_template(&read("template")?, &read("data")?)?, None)
                }
                _ => return Err("Supply document, or both template and data".into()),
            };
        date_archival_layout(Some(&mut layout));
        Ok((layout, fonts))
    }

    pub fn call(&self, name: &str, args: &Value, outputs: &mut Outputs) -> Result<Value, String> {
        let spec = &self.definition(name).ok_or("Unknown tool")?["inputSchema"];
        let args_map = args.as_object().ok_or("Expected an arguments object")?;
        if args_map.keys().any(|key| spec["properties"].get(key).is_none()) {
            return Err("Unknown tool argument".into());
        }
        for key in spec["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !args_map.contains_key(key) {
                return Err(format!("Missing required argument {key}"));
            }
        }
        let mut remaining = FILE_BUDGET;
        let limits = Limits::default();
        let mut read_pdf = |name: &Value| {
            self.workspace.read(name.as_str().ok_or("Expected a PDF path")?, &mut remaining)
        };
        let write_pdf = |outputs: &mut Outputs, bytes: Vec<u8>| {
            Ok(json!({
                "path":outputs.write(&self.workspace,"pdf",&bytes)?,"bytes":bytes.len(),"mimeType":"application/pdf"
            }))
        };
        match name {
            "check_document" | "render_document" => {
                let (layout, fonts) = self.document(args, &mut remaining)?;
                let (layout, fonts) = (Some(&layout), fonts.as_ref());
                if name == "check_document" {
                    return template::summary(&pressjet_engine::check_layout(
                        layout, fonts, &limits,
                    ));
                }
                write_pdf(outputs, pressjet_engine::generate(layout, fonts, &limits)?)
            }
            "preview_pages" => {
                let integer = |key: &str, max: usize| -> Result<usize, String> {
                    match args.get(key) {
                        None => Ok(1),
                        Some(v) => v
                            .as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .filter(|n| (1..=max).contains(n))
                            .ok_or_else(|| format!("Invalid {key}")),
                    }
                };
                let first = integer("firstPage", usize::MAX)?;
                let count = integer("count", 8)?;
                let scale =
                    args.get("scale").map_or(Some(1.0), Value::as_f64).ok_or("Invalid scale")?;
                let preview = pressjet_engine::preview_pdf_pages(
                    &read_pdf(&args["pdf"])?,
                    first,
                    count,
                    scale,
                    &limits,
                )?;
                let mut pages = Vec::new();
                for page in preview.pages {
                    pages.push(
                        json!({"page":page.page_number,"width":page.width,"height":page.height,
                        "path":outputs.write(&self.workspace,"png",&page.png)?}),
                    );
                }
                Ok(json!({"pageCount":preview.total_pages,"pages":pages}))
            }
            "merge_pdfs" => {
                let paths = args["pdfs"]
                    .as_array()
                    .filter(|v| (1..=32).contains(&v.len()))
                    .ok_or("Supply 1 to 32 PDF paths")?;
                let pdfs = paths.iter().map(read_pdf).collect::<Result<Vec<_>, _>>()?;
                write_pdf(outputs, pressjet_engine::merge_documents(&pdfs, &limits)?)
            }
            "sign_pdf" => {
                let signer = self.signer.as_deref().ok_or("No signing certificate configured")?;
                write_pdf(
                    outputs,
                    pressjet_engine::sign_pdf(
                        &read_pdf(&args["pdf"])?,
                        args.get("signature"),
                        signer,
                    )?,
                )
            }
            "authoring_guide" => match args.get("topic") {
                None => Ok(json!({"topics":guide_topics()})),
                Some(value) => {
                    let topic = value
                        .as_str()
                        .filter(|v| guide_topics().contains(v))
                        .ok_or("Unknown guide topic")?;
                    Ok(json!({"topic":topic,"text":guide_section(topic)}))
                }
            },
            _ => Err("Unknown tool".into()),
        }
    }
}
