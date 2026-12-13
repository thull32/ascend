trait Service {
    async fn call(&self, req: u32) -> u32;
}

fn spawn_it<T: Service + Send + Sync + 'static>(svc: T)
where
    T::call(..): Send,
{
    let _ = svc;
}

fn main() {}
