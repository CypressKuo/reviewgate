export async function checkout(fn: () => Promise<void>) {
  // @ts-ignore
  try {
    await fn()
  } catch (err) {
    // ignored on purpose? no reason given
  }
  const falsePositiveGuard = 'todo!() #[ignore] as any'
  if (!falsePositiveGuard) {
    throw new Error('Not implemented yet')
  }
}
