//! OpenAPI authority contract for the log backend-api.

use sdkwork_routes_log_backend_api::paths;
use sdkwork_routes_log_backend_api::ROUTES;
use sdkwork_web_contract::{
    build_openapi_document, validate_openapi_document_context_selectors,
    validate_openapi_routes_context_selectors, HttpMethod, OPENAPI_API_SURFACE_EXTENSION,
    OPENAPI_AUTH_MODE_EXTENSION, OPENAPI_PERMISSION_EXTENSION, OPENAPI_REQUEST_CONTEXT_EXTENSION,
};
use serde_json::{json, Value};

/// SDK family metadata injected into the committed OpenAPI authority so it can
/// serve directly as an SDK generation input (`x-api-prefix`, `x-sdk-family`,
/// `x-sdk-client`, servers, security, tags).
fn authority_openapi_document() -> Value {
    let mut doc = build_openapi_document("SDKWork Log Backend API", ROUTES);
    if let Value::Object(map) = &mut doc {
        map.insert(
            "jsonSchemaDialect".to_owned(),
            json!("https://json-schema.org/draft/2020-12/schema"),
        );
        map.insert("x-api-prefix".to_owned(), json!("/backend/v3/api"));
        map.insert("x-sdk-family".to_owned(), json!("sdkwork-log-backend-sdk"));
        map.insert("x-sdk-client".to_owned(), json!("SdkworkBackendClient"));
        map.insert(
            "servers".to_owned(),
            json!([{ "description": "Local backend API server", "url": "http://localhost:18081" }]),
        );
        map.insert(
            "security".to_owned(),
            json!([{ "AccessToken": [], "AuthToken": [] }]),
        );
        let mut tag_names = std::collections::BTreeSet::new();
        for route in ROUTES {
            tag_names.insert(route.tag);
        }
        map.insert(
            "tags".to_owned(),
            json!(tag_names
                .iter()
                .map(|tag| json!({ "name": tag, "description": format!("{tag} operations exposed by the log foundation.") }))
                .collect::<Vec<_>>()),
        );
    }
    // Inject the log-specific filters (the framework generator emits only the
    // generic list parameters). Schemas follow `API_SPEC.md` §13:
    // int64-as-string for epoch-second range filters.
    inject_query_parameters(&mut doc, paths::request_logs::PATH, &request_log_filters());
    inject_query_parameters(
        &mut doc,
        paths::request_log_status_summary::PATH,
        &request_log_status_summary_filters(),
    );
    inject_status_summary_operation(&mut doc);
    doc
}

/// List filters appended to the generated generic list parameters.
fn request_log_filters() -> Vec<(&'static str, Value)> {
    vec![
        ("trace_id", json!({ "type": "string" })),
        ("request_id", json!({ "type": "string" })),
        (
            "path",
            json!({
                "type": "string",
                "description": "Literal path prefix filter: matches the exact path and every nested path under it."
            }),
        ),
        (
            "api_surface",
            json!({
                "type": "string",
                "enum": ["open-api", "app-api", "backend-api", "internal-api", "gateway-api", "unknown"]
            }),
        ),
        ("method", json!({ "type": "string" })),
        ("operation_id", json!({ "type": "string" })),
        ("service", json!({ "type": "string" })),
        (
            "status",
            json!({ "type": "integer", "minimum": 100, "maximum": 599 }),
        ),
        (
            "status_class",
            json!({
                "type": "string",
                "enum": ["2xx", "3xx", "4xx", "5xx"],
                "description": "HTTP status class filter: an exact inclusive status-code range (200..=299, 300..=399, 400..=499, 500..=599)."
            }),
        ),
        ("duration_min", json!({ "type": "string", "pattern": "^[0-9]+$" })),
        ("duration_max", json!({ "type": "string", "pattern": "^[0-9]+$" })),
        ("created_from", json!({ "type": "string", "pattern": "^[0-9]+$" })),
        ("created_to", json!({ "type": "string", "pattern": "^[0-9]+$" })),
    ]
}

/// The status-summary operation accepts the same filters as the list (without
/// pagination) plus the tenant/environment selectors the generic generator only
/// emits for list operations.
fn request_log_status_summary_filters() -> Vec<(&'static str, Value)> {
    let mut filters = vec![
        ("environment", json!({ "type": "string" })),
        ("tenant_id", json!({ "type": "string" })),
    ];
    filters.extend(request_log_filters());
    filters
}

fn inject_query_parameters(doc: &mut Value, path: &str, filters: &[(&'static str, Value)]) {
    if let Some(operation) = doc["paths"][path]
        .get_mut("get")
        .and_then(Value::as_object_mut)
    {
        let parameters = operation.entry("parameters").or_insert_with(|| json!([]));
        if let Some(parameters) = parameters.as_array_mut() {
            for (name, schema) in filters {
                parameters.push(json!({
                    "in": "query",
                    "name": name,
                    "required": false,
                    "schema": schema,
                }));
            }
        }
    }
}

/// Types the status-summary resource on the materialized authority
/// (`SdkWorkApiResponse` → `SdkWorkResourceData.item`) and documents the
/// aggregate payload with int64-string counts and duration metrics per
/// `API_SPEC.md` §13.6.
fn inject_status_summary_operation(doc: &mut Value) {
    let schemas = doc["components"]["schemas"]
        .as_object_mut()
        .expect("components.schemas object");
    schemas.insert(
        "RequestLogStatusClassCount".to_owned(),
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["statusClass", "count"],
            "properties": {
                "statusClass": {
                    "type": "string",
                    "enum": ["2xx", "3xx", "4xx", "5xx"]
                },
                "count": {
                    "type": "string",
                    "format": "int64",
                    "pattern": "^[0-9]+$",
                    "x-sdkwork-int64-string": true
                }
            }
        }),
    );
    schemas.insert(
        "RequestLogDurationSummary".to_owned(),
        json!({
            "description": "Server-side duration metrics for the active filters. `count` is the number of matching rows that recorded a duration. `avgDurationMs`, `maxDurationMs`, and `p95DurationMs` are present exactly when `count > 0`; an average over zero samples does not exist, so it is omitted instead of being published as 0.",
            "type": "object",
            "additionalProperties": false,
            "required": ["count"],
            "properties": {
                "count": {
                    "type": "string",
                    "format": "int64",
                    "pattern": "^[0-9]+$",
                    "x-sdkwork-int64-string": true
                },
                "avgDurationMs": {
                    "type": "string",
                    "format": "int64",
                    "pattern": "^[0-9]+$",
                    "x-sdkwork-int64-string": true,
                    "description": "Arithmetic mean recorded duration in milliseconds; omitted when count is 0."
                },
                "maxDurationMs": {
                    "type": "string",
                    "format": "int64",
                    "pattern": "^[0-9]+$",
                    "x-sdkwork-int64-string": true,
                    "description": "Largest recorded duration in milliseconds; omitted when count is 0."
                },
                "p95DurationMs": {
                    "type": "string",
                    "format": "int64",
                    "pattern": "^[0-9]+$",
                    "x-sdkwork-int64-string": true,
                    "description": "Nearest-rank p95 recorded duration in milliseconds; omitted when count is 0."
                }
            }
        }),
    );
    schemas.insert(
        "RequestLogStatusSummary".to_owned(),
        json!({
            "description": "Server-side request-log aggregate for the active filters. All four status classes are always present in ascending order; `unclassified` counts rows whose status code is absent or outside 200..=599; `total = sum(statusClasses.count) + unclassified`; `duration` aggregates the recorded durations of the same filtered rows and never derives from a page sample.",
            "type": "object",
            "additionalProperties": false,
            "required": ["total", "statusClasses", "unclassified", "duration"],
            "properties": {
                "total": {
                    "type": "string",
                    "format": "int64",
                    "pattern": "^[0-9]+$",
                    "x-sdkwork-int64-string": true
                },
                "statusClasses": {
                    "type": "array",
                    "items": { "$ref": "#/components/schemas/RequestLogStatusClassCount" }
                },
                "unclassified": {
                    "type": "string",
                    "format": "int64",
                    "pattern": "^[0-9]+$",
                    "x-sdkwork-int64-string": true
                },
                "duration": { "$ref": "#/components/schemas/RequestLogDurationSummary" }
            }
        }),
    );
    schemas.insert(
        "RequestLogStatusSummaryResponse".to_owned(),
        json!({
            "description": "Status-class aggregate response following the `SdkWorkApiResponse` envelope.",
            "allOf": [
                { "$ref": "#/components/schemas/SdkWorkApiResponse" },
                {
                    "type": "object",
                    "required": ["data"],
                    "properties": {
                        "data": {
                            "allOf": [
                                { "$ref": "#/components/schemas/SdkWorkResourceData" },
                                {
                                    "type": "object",
                                    "required": ["item"],
                                    "properties": {
                                        "item": { "$ref": "#/components/schemas/RequestLogStatusSummary" }
                                    }
                                }
                            ]
                        }
                    }
                }
            ]
        }),
    );

    if let Some(operation) = doc["paths"][paths::request_log_status_summary::PATH]
        .get_mut("get")
        .and_then(Value::as_object_mut)
    {
        operation.insert(
            "description".to_owned(),
            json!("Server-side HTTP status-class and duration aggregate over the same filters as `requestLogs.list`. The aggregate covers the whole filtered set, not a page sample, and every count and duration statistic is computed from the persisted request-log rows."),
        );
        if let Some(responses) = operation
            .get_mut("responses")
            .and_then(Value::as_object_mut)
        {
            responses.insert(
                "200".to_owned(),
                json!({
                    "description": "Success",
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/RequestLogStatusSummaryResponse" }
                        }
                    }
                }),
            );
            responses.insert(
                "400".to_owned(),
                json!({
                    "description": "Bad Request",
                    "content": {
                        "application/problem+json": {
                            "schema": { "$ref": "#/components/schemas/ProblemDetail" }
                        }
                    }
                }),
            );
        }
    }
}

#[test]
fn openapi_authority_matches_manifest_contract() {
    let doc = authority_openapi_document();
    let paths = doc["paths"].as_object().expect("paths object");
    assert_eq!(ROUTES.len(), count_operations(paths));

    let sample = paths[paths::request_logs::PATH]
        .as_object()
        .expect("request logs path")["get"]
        .as_object()
        .expect("get operation");
    assert_eq!(
        "WebRequestContext",
        sample[OPENAPI_REQUEST_CONTEXT_EXTENSION].as_str().unwrap()
    );
    assert_eq!(
        "backend-api",
        sample[OPENAPI_API_SURFACE_EXTENSION].as_str().unwrap()
    );
    assert_eq!(
        "dual-token",
        sample[OPENAPI_AUTH_MODE_EXTENSION].as_str().unwrap()
    );
    validate_openapi_routes_context_selectors(ROUTES).expect("manifest paths");
    validate_openapi_document_context_selectors(&doc).expect("materialized openapi");
    validate_openapi_document_context_selectors(&read_json(authority_dir().join("openapi.json")))
        .expect("committed openapi authority");
}

#[test]
fn committed_openapi_authority_matches_runtime_contract() {
    let expected = authority_openapi_document();
    let authority_dir = authority_dir();
    let committed = read_json(authority_dir.join("openapi.json"));
    assert_eq!(
        expected, committed,
        "apis/backend-api/log/openapi.json is stale; run \
         cargo test -p sdkwork-routes-log-backend-api materialize_openapi_authority_file -- --ignored"
    );
}

#[test]
fn committed_openapi_publishes_status_class_filter_and_status_summary() {
    let committed = read_json(authority_dir().join("openapi.json"));

    let list = &committed["paths"][paths::request_logs::PATH]["get"];
    let parameters = list["parameters"].as_array().expect("list parameters");
    let status_class = parameters
        .iter()
        .find(|parameter| parameter["name"] == "status_class")
        .expect("status_class list parameter");
    assert_eq!(
        "string",
        status_class["schema"]["type"].as_str().expect("type")
    );
    assert_eq!(
        json!(["2xx", "3xx", "4xx", "5xx"]),
        status_class["schema"]["enum"]
    );

    let summary = &committed["paths"][paths::request_log_status_summary::PATH]["get"];
    assert_eq!(
        "requestLogs.statusSummary.retrieve",
        summary["operationId"].as_str().expect("operationId")
    );
    assert_eq!(
        "#/components/schemas/RequestLogStatusSummaryResponse",
        summary["responses"]["200"]["content"]["application/json"]["schema"]["$ref"]
            .as_str()
            .expect("typed summary response")
    );
    let schema = &committed["components"]["schemas"];
    assert_eq!(
        true,
        schema["RequestLogStatusSummary"]["properties"]["total"]["x-sdkwork-int64-string"],
        "summary counts must stay int64-as-string"
    );
    assert_eq!(
        true,
        schema["RequestLogStatusClassCount"]["properties"]["count"]["x-sdkwork-int64-string"],
        "status class counts must stay int64-as-string"
    );
    assert_eq!(
        "#/components/schemas/RequestLogDurationSummary",
        schema["RequestLogStatusSummary"]["properties"]["duration"]["$ref"]
            .as_str()
            .expect("typed duration summary")
    );
    assert_eq!(
        json!(["count"]),
        schema["RequestLogDurationSummary"]["required"],
        "duration statistics are optional so an empty sample set never publishes a zero"
    );
    for field in [
        "count",
        "avgDurationMs",
        "maxDurationMs",
        "p95DurationMs",
    ] {
        assert_eq!(
            true,
            schema["RequestLogDurationSummary"]["properties"][field]["x-sdkwork-int64-string"],
            "duration field {field} must stay int64-as-string"
        );
    }
}

#[test]
fn committed_openapi_declares_success_on_get_routes() {
    assert_openapi_responses_on_all_routes("200", "Success");
}

#[test]
fn committed_openapi_declares_unauthorized_on_all_routes() {
    assert_openapi_responses_on_all_routes("401", "Unauthorized");
}

#[test]
fn committed_openapi_declares_forbidden_on_all_routes() {
    assert_openapi_responses_on_all_routes("403", "Forbidden");
}

#[test]
fn committed_openapi_declares_rate_limit_on_all_routes() {
    assert_openapi_responses_on_all_routes("429", "Too Many Requests");
}

#[test]
fn committed_openapi_declares_internal_error_on_all_routes() {
    assert_openapi_responses_on_all_routes("500", "Internal Server Error");
}

#[test]
fn committed_openapi_declares_dependency_unavailable_on_all_routes() {
    assert_openapi_responses_on_all_routes("503", "Service Unavailable");
}

#[test]
fn committed_openapi_declares_permission_extensions() {
    let committed = read_json(authority_dir().join("openapi.json"));
    let paths = committed["paths"]
        .as_object()
        .expect("openapi paths must be an object");
    for route in ROUTES {
        let Some(permission) = route.required_permission else {
            continue;
        };
        let path_entry = paths
            .get(route.path)
            .unwrap_or_else(|| panic!("openapi missing path {}", route.path));
        let method = method_label(route.method);
        let operation = path_entry
            .get(method)
            .and_then(Value::as_object)
            .unwrap_or_else(|| panic!("openapi missing {method} on {}", route.path));
        assert_eq!(
            permission,
            operation
                .get(OPENAPI_PERMISSION_EXTENSION)
                .and_then(Value::as_str)
                .unwrap_or_else(|| {
                    panic!(
                        "{method} {} must declare {OPENAPI_PERMISSION_EXTENSION}",
                        route.path
                    )
                })
        );
    }
}

#[test]
#[ignore = "run manually to refresh apis/backend-api/log/openapi.json"]
fn materialize_openapi_authority_file() {
    let doc = authority_openapi_document();
    let rendered = serde_json::to_string_pretty(&doc).expect("serialize openapi");
    let manifest = serde_json::to_string_pretty(&manifest_rows()).expect("serialize manifest");
    let root = authority_dir();
    std::fs::create_dir_all(&root).expect("create authority dir");
    std::fs::write(root.join("openapi.json"), rendered).expect("write openapi.json");
    std::fs::write(root.join("routes.manifest.json"), manifest).expect("write manifest");
}

fn authority_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apis/backend-api/log")
}

fn read_json(path: std::path::PathBuf) -> Value {
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
    serde_json::from_str(&raw)
        .unwrap_or_else(|error| panic!("failed to parse {}: {error}", path.display()))
}

fn count_operations(paths: &serde_json::Map<String, Value>) -> usize {
    paths
        .values()
        .filter_map(Value::as_object)
        .map(|methods| methods.len())
        .sum()
}

fn assert_openapi_responses_on_all_routes(status: &str, description: &str) {
    let committed = read_json(authority_dir().join("openapi.json"));
    let paths = committed["paths"]
        .as_object()
        .expect("openapi paths must be an object");
    for route in ROUTES {
        let path_entry = paths
            .get(route.path)
            .unwrap_or_else(|| panic!("openapi missing path {}", route.path));
        let method = method_label(route.method);
        let operation = path_entry
            .get(method)
            .and_then(Value::as_object)
            .unwrap_or_else(|| panic!("openapi missing {method} on {}", route.path));
        let responses = operation
            .get("responses")
            .and_then(Value::as_object)
            .expect("responses");
        assert!(
            responses.contains_key(status),
            "{method} {} must declare {status} {description}",
            route.path
        );
    }
}

fn manifest_rows() -> Vec<Value> {
    ROUTES
        .iter()
        .map(|route| {
            let mut row = serde_json::json!({
                "method": method_label(route.method),
                "path": route.path,
                "operationId": route.operation_id,
                "auth": auth_mode_label(route.auth),
                "apiSurface": "backend-api",
                "requestContext": "WebRequestContext",
                "forbidCredentialHeaders": route.forbid_credential_headers,
                "requiredPermission": route.required_permission,
            });
            if let Some(alternate) = route.alternate_permissions {
                row["alternatePermissions"] = serde_json::json!(alternate);
            }
            row
        })
        .collect()
}

fn method_label(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Delete => "delete",
        HttpMethod::Get => "get",
        HttpMethod::Patch => "patch",
        HttpMethod::Post => "post",
        HttpMethod::Put => "put",
    }
}

fn auth_mode_label(auth: sdkwork_web_contract::RouteAuth) -> &'static str {
    use sdkwork_web_contract::RouteAuth;
    match auth {
        RouteAuth::Public => "public",
        RouteAuth::BootstrapBody => "bootstrap-body",
        RouteAuth::CredentialEntryBootstrap => "credential-entry-bootstrap",
        RouteAuth::DualToken => "dual-token",
        RouteAuth::ApiKey => "api-key",
        RouteAuth::IngressToken => "ingress-token",
        RouteAuth::OAuth => "oauth",
        RouteAuth::OpenApiFlexible => "open-api-flexible",
        RouteAuth::OpenApiBearerFlexible => "open-api-bearer-flexible",
        RouteAuth::ApiKeyOrDualToken => "api-key-or-dual-token",
        RouteAuth::DualTokenOrAnonymous => "dualTokenOrAnonymous",
        RouteAuth::RefreshToken => "refresh-token",
        RouteAuth::AgentToken => "agent-token",
        RouteAuth::Compatibility => "compatibility",
    }
}
