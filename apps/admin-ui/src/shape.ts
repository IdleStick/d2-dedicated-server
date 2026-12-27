// Small runtime checks for what the server sends; the TypeScript types are derived from them.
export type Guard<T> = (value: unknown) => value is T
export type Infer<G> = G extends Guard<infer T> ? T : never

export const str: Guard<string> = (v): v is string => typeof v === 'string'
export const num: Guard<number> = (v): v is number => typeof v === 'number' && Number.isFinite(v)
export const bool: Guard<boolean> = (v): v is boolean => typeof v === 'boolean'

export function oneOf<const T extends string>(...values: T[]): Guard<T> {
  return (v): v is T => values.includes(v as T)
}

export function nullable<T>(guard: Guard<T>): Guard<T | null> {
  return (v): v is T | null => v === null || guard(v)
}

export function list<T>(guard: Guard<T>): Guard<T[]> {
  return (v): v is T[] => Array.isArray(v) && v.every((item) => guard(item))
}

export function either<A, B>(a: Guard<A>, b: Guard<B>): Guard<A | B> {
  return (v): v is A | B => a(v) || b(v)
}

type Fields = Record<string, Guard<unknown>>

export function shape<F extends Fields>(fields: F): Guard<{ [K in keyof F]: Infer<F[K]> }> {
  return (v): v is { [K in keyof F]: Infer<F[K]> } =>
    typeof v === 'object' &&
    v !== null &&
    Object.entries(fields).every(([name, guard]) => guard((v as Record<string, unknown>)[name]))
}
