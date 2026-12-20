//! Recipes (docs/edots/plan.md, New workings from API docs): a job that worked, saved by name as its tool calls,
//! and re-run by name. Only reading tools may be in a recipe; `propose` may be, and then each run asks the owner
//! again. A recipe is settings, not code.

use std::sync::{Arc, OnceLock};

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use edots_core::{Recipe, RecipeStep, StepKind};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::{Registry, Tool, ToolCtx, ToolOutput, args, schema};

/// The tools a recipe may call.
pub const RECIPE_TOOLS: [&str; 15] = [
    "list_actions",
    "start_runner",
    "wait_run",
    "run_status",
    "propose",
    "read_file",
    "write_xlsx",
    "run_query",
    "api_search",
    "docs_search",
    "knowledge_search",
    "web_read",
    "web_search",
    "recall",
    "send_file",
];

/// A recipe to save.
#[derive(Deserialize, JsonSchema)]
pub struct SaveArgs {
    /// Lower case, letters, digits and _ (for example ajio_late_pickups).
    pub name: String,
    /// What it makes, in a line.
    pub about: String,
    /// The tool calls in order, as they worked in this task.
    pub steps: Vec<StepArgs>,
}

#[derive(Deserialize, JsonSchema)]
pub struct StepArgs {
    pub tool: String,
    #[serde(default)]
    pub args: Value,
}

fn valid_name(n: &str) -> bool {
    n.len() >= 2
        && n.len() <= 32
        && n.starts_with(|c: char| c.is_ascii_lowercase())
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

pub struct SaveRecipe;

#[async_trait]
impl Tool for SaveRecipe {
    fn name(&self) -> &'static str {
        "save_recipe"
    }
    fn description(&self) -> &'static str {
        "Save a job that worked as a recipe the owner can re-run by name: its tool calls in order. Only when the \
         owner asks to keep it."
    }
    fn parameters(&self) -> Value {
        schema::<SaveArgs>()
    }
    fn coordinator_only(&self) -> bool {
        true
    }
    async fn call(&self, ctx: &ToolCtx, v: Value) -> Result<ToolOutput> {
        let a: SaveArgs = args(v)?;
        if !valid_name(&a.name) {
            bail!("a recipe name is 2 to 32 lower-case letters, digits and _");
        }
        if a.steps.is_empty() || a.steps.len() > 30 {
            bail!("a recipe has 1 to 30 steps");
        }
        for s in &a.steps {
            if !RECIPE_TOOLS.contains(&s.tool.as_str()) {
                bail!(
                    "{} cannot be in a recipe (allowed: {})",
                    s.tool,
                    RECIPE_TOOLS.join(", ")
                );
            }
        }
        let recipe = Recipe {
            name: a.name.clone(),
            about: a.about.chars().take(500).collect(),
            steps: a
                .steps
                .into_iter()
                .map(|s| RecipeStep {
                    tool: s.tool,
                    args: if s.args.is_null() {
                        Value::Object(Default::default())
                    } else {
                        s.args
                    },
                })
                .collect(),
            task_id: ctx.task_id.clone(),
        };
        ctx.store.put_recipe(&recipe).await?;
        Ok(ToolOutput::text(format!(
            "saved recipe {} ({} steps)",
            recipe.name,
            recipe.steps.len()
        )))
    }
}

/// No arguments.
#[derive(Deserialize, JsonSchema)]
pub struct NoArgs {}

pub struct ListRecipes;

#[async_trait]
impl Tool for ListRecipes {
    fn name(&self) -> &'static str {
        "list_recipes"
    }
    fn description(&self) -> &'static str {
        "The saved recipes: name, what each makes and its steps."
    }
    fn parameters(&self) -> Value {
        schema::<NoArgs>()
    }
    async fn call(&self, ctx: &ToolCtx, _v: Value) -> Result<ToolOutput> {
        let list = ctx.store.recipes().await?;
        Ok(ToolOutput::text(if list.is_empty() {
            "no recipes saved".into()
        } else {
            list.iter()
                .map(|r| {
                    let tools: Vec<&str> = r.steps.iter().map(|s| s.tool.as_str()).collect();
                    format!("{}: {} ({})", r.name, r.about, tools.join(" > "))
                })
                .collect::<Vec<_>>()
                .join("\n")
        }))
    }
}

/// Which recipe.
#[derive(Deserialize, JsonSchema)]
pub struct RunArgs {
    pub name: String,
}

/// Re-runs a recipe's calls through the registry (set once the registry is built: [`with_recipes`]).
pub struct RunRecipe {
    registry: Arc<OnceLock<Arc<Registry>>>,
}

#[async_trait]
impl Tool for RunRecipe {
    fn name(&self) -> &'static str {
        "run_recipe"
    }
    fn description(&self) -> &'static str {
        "Run a saved recipe by name: its tool calls in order. Returns what each step gave."
    }
    fn parameters(&self) -> Value {
        schema::<RunArgs>()
    }
    async fn call(&self, ctx: &ToolCtx, v: Value) -> Result<ToolOutput> {
        let a: RunArgs = args(v)?;
        let reg = self
            .registry
            .get()
            .ok_or_else(|| anyhow!("recipes are not set up in this build"))?;
        let recipe = ctx
            .store
            .recipes()
            .await?
            .into_iter()
            .find(|r| r.name == a.name)
            .ok_or_else(|| anyhow!("no recipe {}: call list_recipes", a.name))?;
        let mut out = ToolOutput::default();
        let mut lines = vec![format!("recipe {}: {}", recipe.name, recipe.about)];
        for (i, s) in recipe.steps.iter().enumerate() {
            if !RECIPE_TOOLS.contains(&s.tool.as_str()) {
                lines.push(format!(
                    "step {}: {} is not allowed in a recipe; stopped",
                    i + 1,
                    s.tool
                ));
                break;
            }
            let Some(tool) = reg.get(&s.tool) else {
                lines.push(format!(
                    "step {}: {} is not in this build; stopped",
                    i + 1,
                    s.tool
                ));
                break;
            };
            ctx.step(
                StepKind::ToolCall,
                format!(
                    "recipe {} step {}: {} {}",
                    recipe.name,
                    i + 1,
                    s.tool,
                    s.args
                ),
            )
            .await;
            match tool.call(ctx, s.args.clone()).await {
                Ok(o) => {
                    lines.push(format!("step {} ({}): {}", i + 1, s.tool, o.text));
                    out.files.extend(o.files);
                }
                Err(e) => {
                    lines.push(format!("step {} ({}): error: {e}; stopped", i + 1, s.tool));
                    break;
                }
            }
        }
        out.text = lines.join("\n");
        Ok(out)
    }
}

/// The registry with the recipe tools, `run_recipe` able to call the others.
pub fn with_recipes(mut r: Registry) -> Arc<Registry> {
    let handle: Arc<OnceLock<Arc<Registry>>> = Arc::new(OnceLock::new());
    r.add(Arc::new(SaveRecipe));
    r.add(Arc::new(ListRecipes));
    r.add(Arc::new(RunRecipe {
        registry: handle.clone(),
    }));
    let reg = Arc::new(r);
    let _ = handle.set(reg.clone());
    reg
}
