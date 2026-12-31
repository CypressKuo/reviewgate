export async function checkout(fn: () => Promise<void>) {
  await fn()
}
