// If a part of the page cannot be drawn, React takes the whole page away. This says so and offers a way out instead.
import { Component } from 'react';
import type { ReactNode } from 'react';

export class Whole extends Component<{ children: ReactNode }, { broken: boolean }> {
  state = { broken: false };
  static getDerivedStateFromError = () => ({ broken: true });
  render() {
    if (!this.state.broken) return this.props.children;
    return <main className="broken" role="alert"><h1>This page could not be shown</h1><p>Your workings go on as planned. Load the page again. If it stays like this, open another page.</p><p><button type="button" onClick={() => location.reload()}>Load again</button> <a href="/workings">Workings</a></p></main>;
  }
}
