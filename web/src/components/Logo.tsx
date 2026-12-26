/** Logo du déployeur : une route part d'une source (le point), tourne et s'achève sur une flèche de mise en production.
 *  Le trait court en dessous évoque la file d'attente des déploiements. Tracé en 32 × 32, lisible dès 16 px. */
export default function Logo({ size = 32, className = "" }: { size?: number; className?: string }) {
  return (
    <svg width={size} height={size} viewBox="0 0 32 32" role="img" aria-label="Deployer" className={`shrink-0 ${className}`}>
      <rect width="32" height="32" rx="8" className="fill-primary" />
      <g fill="none" stroke="currentColor" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round" className="text-primary-content">
        <path d="M9.5 23V15a6 6 0 0 1 6-6h4" />
        <path d="M15 23h7.5" opacity=".55" />
        <circle cx="9.5" cy="23" r="3" fill="currentColor" stroke="none" />
        <path d="M19.5 4.5 27 9l-7.5 4.5z" fill="currentColor" stroke="none" />
      </g>
    </svg>
  );
}
