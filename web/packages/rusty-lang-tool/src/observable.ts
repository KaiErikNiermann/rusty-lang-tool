/** Called with each new value. */
export type Listener<T> = (value: T) => void;

/** A value that changes over time. `subscribe` follows the Svelte store contract. */
export interface Readable<T> {
  /** The current value. */
  get(): T;
  /** Call `fn` now with the current value and on every change; returns the unsubscribe function. */
  subscribe(fn: Listener<T>): () => void;
}

/** A {@link Readable} that its owner can set. */
export class Store<T> implements Readable<T> {
  private readonly listeners = new Set<Listener<T>>();

  constructor(private value: T) {}

  get(): T {
    return this.value;
  }

  set(value: T): void {
    this.value = value;
    for (const fn of this.listeners) fn(value);
  }

  subscribe(fn: Listener<T>): () => void {
    this.listeners.add(fn);
    fn(this.value);
    return () => this.listeners.delete(fn);
  }
}

/** A stream of events with no current value. */
export interface EventSource<E> {
  /** Call `fn` on every later event; returns the unsubscribe function. */
  subscribe(fn: Listener<E>): () => void;
}

/** An {@link EventSource} that its owner can emit on. */
export class Emitter<E> implements EventSource<E> {
  private readonly listeners = new Set<Listener<E>>();

  emit(event: E): void {
    for (const fn of this.listeners) fn(event);
  }

  subscribe(fn: Listener<E>): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  clear(): void {
    this.listeners.clear();
  }
}
