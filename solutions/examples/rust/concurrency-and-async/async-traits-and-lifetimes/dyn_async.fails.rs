trait Service {
    async fn call(&self, req: u32) -> u32;
}
struct S;
impl Service for S {
    async fn call(&self, req: u32) -> u32 { req }
}
fn main() {
    let _b: Box<dyn Service> = Box::new(S);
}
