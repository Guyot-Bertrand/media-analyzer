/**
 * Relie le test qui l'appelle aux exigences citées, pour `cargo xtask trace` (lecture du source).
 * Sans effet à l'exécution. Arguments littéraux seulement, jamais dans un `test.each`.
 */
export function covers(...ids: string[]): void {
  void ids;
}
