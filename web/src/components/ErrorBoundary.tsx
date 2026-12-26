import { Component, type ReactNode } from "react";

/** Filet de sécurité : une page qui lève une exception affiche une erreur au lieu d'un écran blanc (la barre de navigation reste utilisable). */
export class ErrorBoundary extends Component<{ children: ReactNode; /** Mode compact : une carte d'un tableau de bord qui plante n'emporte pas le reste de la page. */ inline?: string }, { error?: Error }> {
  state: { error?: Error } = {};
  static getDerivedStateFromError(error: Error) { return { error }; }
  componentDidCatch(error: Error) { console.error("Erreur d'affichage", error); }
  render() {
    if (!this.state.error) return this.props.children;
    if (this.props.inline)
      return (
        <div role="alert" data-testid="erreur-carte" className="alert alert-error alert-soft text-sm">
          <span><strong>{this.props.inline} : erreur d'affichage.</strong> <span className="font-mono">{this.state.error.message}</span></span>
          <button className="btn btn-xs" onClick={() => this.setState({ error: undefined })}>Réessayer</button>
        </div>
      );
    return (
      <div role="alert" data-testid="erreur-affichage" className="alert alert-error m-6 flex-col items-start">
        <strong>Cette page a rencontré une erreur.</strong>
        <span className="font-mono text-sm">{this.state.error.message}</span>
        <button className="btn btn-sm" onClick={() => this.setState({ error: undefined })}>Réessayer</button>
      </div>
    );
  }
}
