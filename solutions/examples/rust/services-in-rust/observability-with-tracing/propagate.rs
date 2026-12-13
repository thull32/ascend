// aux: the traceparent round trip between two services, printed
use std::collections::HashMap;

use opentelemetry::global;
use opentelemetry::trace::{TraceContextExt, TracerProvider as _};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing_opentelemetry::OpenTelemetrySpanExt;
use tracing_subscriber::prelude::*;

/// The API side: the current span's context as headers for an outbound call.
fn trace_headers() -> HashMap<String, String> {
    let cx = tracing::Span::current().context();
    let mut carrier = HashMap::new();
    global::get_text_map_propagator(|p| p.inject_context(&cx, &mut carrier));
    carrier
}

/// The grading service's side: continue the caller's trace.
fn grade(headers: &HashMap<String, String>) {
    let parent = global::get_text_map_propagator(|p| p.extract(headers));
    let span = tracing::info_span!("grade", cases = 3);
    let _ = span.set_parent(parent);
    let cx = span.context();
    let sc = cx.span().span_context().clone();
    println!(
        "grade span:    trace {} span {}",
        sc.trace_id(),
        sc.span_id()
    );
}

fn main() {
    let provider = SdkTracerProvider::builder().build();
    tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("demo")))
        .init();
    global::set_text_map_propagator(TraceContextPropagator::new());

    let request = tracing::info_span!("request", method = "POST", uri = "/api/submissions");
    request.in_scope(|| {
        let cx = tracing::Span::current().context();
        let sc = cx.span().span_context().clone();
        println!(
            "request span:  trace {} span {}",
            sc.trace_id(),
            sc.span_id()
        );
        let headers = trace_headers();
        println!("traceparent:   {}", headers["traceparent"]);
        grade(&headers);
    });
}
