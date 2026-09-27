use crate::support::{add_serde_derives, parse_integer, set_once, task_path};
use proc_macro::TokenStream;
use quote::quote;
use syn::{parse_macro_input, ItemStruct, LitInt, LitStr, Type};

#[derive(Clone, Copy)]
enum Mode {
    Normal,
    Map,
    MapReduce,
}

#[derive(Default)]
struct Arguments {
    mode: Option<Mode>,
    output: Option<Type>,
    error: Option<Type>,
    child: Option<Type>,
    max_input: Option<usize>,
    max_result: Option<usize>,
    kind: Option<u16>,
    version: Option<u32>,
}

pub(crate) fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    let task = match task_path() {
        Ok(path) => path,
        Err(error) => return error,
    };
    let mut input = parse_macro_input!(item as ItemStruct);
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        return syn::Error::new_spanned(
            &input.generics,
            "#[task] requires a non-generic struct declaration",
        )
        .to_compile_error()
        .into();
    }
    let arguments = match parse_arguments(attr) {
        Ok(arguments) => arguments,
        Err(error) => return error.to_compile_error().into(),
    };
    if let Err(error) = validate_arguments(&arguments) {
        return error.to_compile_error().into();
    }
    input = add_serde_derives(input, &task);
    render(input, arguments, &task.tokens).into()
}

fn parse_arguments(attr: TokenStream) -> syn::Result<Arguments> {
    let mut arguments = Arguments::default();
    let parser = syn::meta::parser(|meta| {
        if meta.path.is_ident("mode") {
            set_once(
                "task",
                &mut arguments.mode,
                parse_mode(meta.value()?.parse()?)?,
                &meta,
            )
        } else if meta.path.is_ident("output") {
            let value = meta.value()?.parse()?;
            set_once("task", &mut arguments.output, value, &meta)
        } else if meta.path.is_ident("error") {
            let value = meta.value()?.parse()?;
            set_once("task", &mut arguments.error, value, &meta)
        } else if meta.path.is_ident("child") {
            let value = meta.value()?.parse()?;
            set_once("task", &mut arguments.child, value, &meta)
        } else if meta.path.is_ident("max_input") {
            let value = parse_integer::<usize>("task", &meta)?;
            set_once("task", &mut arguments.max_input, value, &meta)
        } else if meta.path.is_ident("max_result") {
            let value = parse_integer::<usize>("task", &meta)?;
            set_once("task", &mut arguments.max_result, value, &meta)
        } else if meta.path.is_ident("kind") {
            let value = parse_integer::<u16>("task", &meta)?;
            set_once("task", &mut arguments.kind, value, &meta)
        } else if meta.path.is_ident("version") {
            let value = parse_version(&meta)?;
            set_once("task", &mut arguments.version, value, &meta)
        } else {
            Err(meta.error("unsupported #[task] argument"))
        }
    });
    syn::parse::Parser::parse(parser, attr)?;
    Ok(arguments)
}

fn parse_version(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<u32> {
    let literal: LitInt = meta.value()?.parse()?;
    let version = literal
        .base10_parse::<u32>()
        .map_err(|_| syn::Error::new_spanned(&literal, "invalid #[task] integer"))?;
    if version == 0 {
        return Err(syn::Error::new_spanned(
            &literal,
            "#[task] version must start at 1",
        ));
    }
    Ok(version)
}

fn parse_mode(value: LitStr) -> syn::Result<Mode> {
    match value.value().as_str() {
        "normal" => Ok(Mode::Normal),
        "map" => Ok(Mode::Map),
        "map_reduce" => Ok(Mode::MapReduce),
        _ => Err(syn::Error::new_spanned(
            value,
            "task mode must be normal, map, or map_reduce",
        )),
    }
}

fn validate_arguments(arguments: &Arguments) -> syn::Result<()> {
    let Some(mode) = arguments.mode else {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            "#[task] requires mode",
        ));
    };
    for (present, name) in [
        (arguments.error.is_some(), "error"),
        (arguments.max_input.is_some(), "max_input"),
        (arguments.max_result.is_some(), "max_result"),
    ] {
        if !present {
            return Err(syn::Error::new(
                proc_macro2::Span::call_site(),
                format!("#[task] requires {name}"),
            ));
        }
    }
    match mode {
        Mode::Normal if arguments.output.is_none() => missing("output"),
        Mode::Normal if arguments.child.is_some() => forbidden("child", "normal"),
        Mode::Map if arguments.child.is_none() => missing("child"),
        Mode::Map if arguments.output.is_some() => forbidden("output", "map"),
        Mode::MapReduce if arguments.child.is_none() => missing("child"),
        Mode::MapReduce if arguments.output.is_none() => missing("output"),
        _ => Ok(()),
    }
}

fn missing(name: &str) -> syn::Result<()> {
    Err(syn::Error::new(
        proc_macro2::Span::call_site(),
        format!("#[task] requires {name} for this mode"),
    ))
}

fn forbidden(name: &str, mode: &str) -> syn::Result<()> {
    Err(syn::Error::new(
        proc_macro2::Span::call_site(),
        format!("#[task] does not accept {name} for {mode} mode"),
    ))
}

fn render(
    input: ItemStruct,
    arguments: Arguments,
    task: &proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    let name = &input.ident;
    let error = arguments.error.expect("validated error");
    let max_input = arguments.max_input.expect("validated input limit");
    let max_result = arguments.max_result.expect("validated result limit");
    let version = arguments.version.unwrap_or(1);
    let identity = quote!(concat!(module_path!(), "::", stringify!(#name)));
    let kind = arguments
        .kind
        .map(|kind| quote!(#kind))
        .unwrap_or_else(|| quote!(#task::__task_kind_of(#identity)));
    let declared_mode = arguments.mode.expect("validated mode");
    let (mode, output, register) = match declared_mode {
        Mode::Normal => {
            let output = arguments.output.expect("validated output");
            (
                quote!(#task::TaskMode::Normal),
                quote!(#output),
                quote!(service.register_normal::<#name>()),
            )
        }
        Mode::Map => (
            quote!(#task::TaskMode::Map),
            quote!(#task::MapReport),
            quote!(service.register_map::<#name>()),
        ),
        Mode::MapReduce => {
            let output = arguments.output.expect("validated output");
            (
                quote!(#task::TaskMode::MapReduce),
                quote!(#output),
                quote!(service.register_map_reduce::<#name>()),
            )
        }
    };
    let child_assertion = match (declared_mode, arguments.child) {
        (Mode::Map, Some(child)) => quote! {
            const _: fn() = || {
                fn assert_child<T: #task::MapTask<Child = #child>>() {}
                assert_child::<#name>();
            };
        },
        (Mode::MapReduce, Some(child)) => quote! {
            const _: fn() = || {
                fn assert_child<T: #task::MapReduceTask<Child = #child>>() {}
                assert_child::<#name>();
            };
        },
        _ => quote! {},
    };
    quote! {
        #input

        impl #task::TaskSpec for #name {
            type Output = #output;
            type Error = #error;
            const KIND: u16 = #kind;
            const IDENTITY: &'static str = #identity;
            const VERSION: u32 = #version;
            const MODE: #task::TaskMode = #mode;
            const MAX_ENCODED_INPUT_BYTES: usize = #max_input;
            const MAX_ENCODED_RESULT_BYTES: usize = #max_result;
        }

        impl #name {
            pub async fn submit(self, service: &#task::TaskService, options: #task::TaskOptions)
                -> ::std::result::Result<#task::TaskHandle<Self>, #task::TaskSubmitError>
            {
                service.submit(self, #task::InstanceTrigger::Now, options).await
            }

            pub async fn submit_at(self, service: &#task::TaskService, at: ::std::time::SystemTime,
                options: #task::TaskOptions)
                -> ::std::result::Result<#task::TaskHandle<Self>, #task::TaskSubmitError>
            {
                service.submit_at(self, at, options).await
            }

            pub async fn submit_after(self, service: &#task::TaskService,
                after: ::std::time::Duration, options: #task::TaskOptions)
                -> ::std::result::Result<#task::TaskHandle<Self>, #task::TaskSubmitError>
            {
                service.submit_after(self, after, options).await
            }

            pub async fn schedule_cron(self, service: &#task::TaskService,
                schedule: #task::CronSchedule, options: #task::TaskOptions)
                -> ::std::result::Result<#task::CronHandle<Self>, #task::CronScheduleError>
            {
                service.schedule_cron(self, schedule, options).await
            }
        }

        #child_assertion

        #task::__inventory::submit! {
            #task::TaskDeclaration {
                kind: <#name as #task::TaskSpec>::KIND,
                identity: <#name as #task::TaskSpec>::IDENTITY,
                version: <#name as #task::TaskSpec>::VERSION,
                mode: <#name as #task::TaskSpec>::MODE,
                register: |service| #register,
            }
        }
    }
}
