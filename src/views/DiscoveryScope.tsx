/** Decorative rings marking the search area. No map or prospect data. */
export function DiscoveryScope() {
  return (
    <svg className="discovery-scope" aria-hidden="true" viewBox="0 0 420 236" fill="none">
      <defs>
        <linearGradient id="scan" x1="0" y1="0" x2="1" y2="0.5">
          <stop stopColor="#91e5ab" stopOpacity="0" />
          <stop offset="1" stopColor="#91e5ab" stopOpacity=".25" />
        </linearGradient>
        <pattern id="pin-grid" width="16" height="16" patternUnits="userSpaceOnUse">
          <circle cx="2" cy="2" r=".8" fill="#aed4bf" opacity=".36" />
        </pattern>
      </defs>
      <path fill="url(#pin-grid)" d="M0 0h420v236H0z" />
      <g transform="translate(243 130)" stroke="#9bddb5">
        {[28, 58, 88, 118, 149, 182].map((r, i) => (
          <circle
            r={r}
            key={r}
            opacity={0.42 - i * 0.05}
            strokeDasharray={i === 4 ? "2 5" : undefined}
          />
        ))}
        <path d="M-209 0H170M0-130V105M-130-130l235 235M-105 105l234-234" opacity=".16" />
        <path d="M0 0L-45-142A149 149 0 0 1 125-81Z" fill="url(#scan)" stroke="none" />
        <path d="M0 0L125-81" opacity=".85" />
        {[
          [-94, -32],
          [-42, 42],
          [22, -55],
          [74, -48],
          [111, 26],
          [-60, -102]
        ].map(([x, y], i) => (
          <g key={x} transform={`translate(${x} ${y})`} stroke={i === 3 ? "#e0fb9c" : "#91e5ab"}>
            {i === 3 && <circle r="17" opacity=".4" />}
            <circle r={i === 3 ? 10 : 6} opacity=".6" />
            <circle r={i === 3 ? 4 : 2.5} fill={i === 3 ? "#e0fb9c" : "#91e5ab"} />
          </g>
        ))}
      </g>
    </svg>
  );
}
