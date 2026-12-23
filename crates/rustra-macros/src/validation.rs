use crate::runtime;
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Error, ItemEnum, ItemStruct, LitInt, LitStr, Path, Result};

pub(super) fn expand(input: ItemStruct) -> Result<TokenStream> {
    let k = runtime()?;
    let name = &input.ident;
    let (generics, types, bounds) = input.generics.split_for_impl();
    let mut checks = Vec::new();
    for field in &input.fields {
        for attr in field.attrs.iter().filter(|a| a.path().is_ident("validate")) {
            let id = field
                .ident
                .as_ref()
                .ok_or_else(|| Error::new_spanned(field, "validation needs named fields"))?;
            attr.parse_nested_meta(|rule|{
                let (condition,code)=if rule.path.is_ident("non_empty"){
                    (quote!(self.#id.trim().is_empty()),"required")
                }else if rule.path.is_ident("min"){
                    let min=rule.value()?.parse::<LitInt>()?;
                    (quote!(self.#id < #min),"below_minimum")
                }else if rule.path.is_ident("nested"){
                    checks.push(quote!{
                        for mut issue in #k::validation::Validate::violations(&self.#id){
                            issue.field=::std::format!("{}.{}",stringify!(#id),issue.field);
                            issues.push(issue);
                        }
                    });
                    return Ok(());
                }else if rule.path.is_ident("custom"){
                    let f=rule.value()?.parse::<Path>()?;
                    (quote!(!#f(&self.#id)),"invalid")
                }else{return Err(rule.error("use non_empty, min, nested or custom"));};
                checks.push(quote!{
                    if #condition {issues.push(#k::validation::Violation{field:stringify!(#id).into(),code:#code});}
                });
                Ok(())
            })?;
        }
    }
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("validate")) {
        attr.parse_nested_meta(|rule| {
            if !rule.path.is_ident("check") {
                return Err(rule.error("use check = function for cross-field validation"));
            }
            let f = rule.value()?.parse::<Path>()?;
            checks.push(quote! {issues.extend(#f(self));});
            Ok(())
        })?;
    }
    Ok(quote! {
        impl #generics #k::validation::Validate for #name #types #bounds{
            fn violations(&self)->::std::vec::Vec<#k::validation::Violation>{
                let mut issues=::std::vec::Vec::new();
                #(#checks)*
                issues
            }
        }
    })
}

pub(super) fn error_enum(input: ItemEnum) -> Result<TokenStream> {
    let k = runtime()?;
    let name = &input.ident;
    let mut arms = Vec::new();
    for variant in &input.variants {
        if !matches!(variant.fields, syn::Fields::Unit) {
            return Err(Error::new_spanned(variant, "expected a unit error variant"));
        }
        let id = &variant.ident;
        let mut code = None;
        let mut status = None;
        for attr in variant.attrs.iter().filter(|a| a.path().is_ident("api")) {
            attr.parse_nested_meta(|m| {
                if m.path.is_ident("status") {
                    status = Some(m.value()?.parse::<LitInt>()?.base10_parse::<u16>()?);
                } else if m.path.is_ident("code") {
                    code = Some(m.value()?.parse::<LitStr>()?);
                } else {
                    return Err(m.error("expected status or code"));
                }
                Ok(())
            })?;
        }
        let status = status
            .filter(|n| (400..600).contains(n))
            .ok_or_else(|| Error::new_spanned(id, "expected a 4xx or 5xx status"))?;
        let code = code.ok_or_else(|| Error::new_spanned(id, "provide a public error code"))?;
        arms.push(quote!{#name::#id=>Self::new(#k::web::http::StatusCode::from_u16(#status).expect("checked status"),#code)});
    }
    Ok(quote! {
        impl ::std::convert::From<#name> for #k::error::ApiError{
            fn from(error:#name)->Self{match error{#(#arms),*}}
        }
    })
}
