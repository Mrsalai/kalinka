// Original vector cover. The window, sky and water inherit the user's palette.
export const skyline = `
<svg class="skyline" aria-hidden="true" viewBox="0 0 360 108" preserveAspectRatio="xMaxYMid slice" fill="none">
  <defs>
    <linearGradient id="sky" x2="0" y2="1">
      <stop stop-color="var(--ok)" stop-opacity=".28"/>
      <stop offset=".78" stop-color="var(--accent)" stop-opacity=".54"/>
      <stop offset="1" stop-color="var(--surface)"/>
    </linearGradient>
    <linearGradient id="sun" x2="0" y2="1">
      <stop stop-color="var(--sun)"/>
      <stop offset="1" stop-color="var(--sun-edge)"/>
    </linearGradient>
    <pattern id="windows" width="5" height="6" patternUnits="userSpaceOnUse">
      <rect width="2.5" height="1.4" fill="var(--accent)" opacity=".52"/>
    </pattern>
    <path id="towers" d="M48 85V71h18V49h18v17h8V45h3v-4h10v4h4v21h8V55h11v22h19V59h9v18h11V66h9V55h17v23h8V61h9V48h6V32h14v17h6V26h3v-4h14v4h3v45h4V43h10V30h16v17h5v23h13V51h14v23h42v11Z"/>
    <path id="palm" d="M0 0Q-4 -33 5 -63Q-6 -62 -16 -46Q-15 -54 -11 -59L-14 -58Q-8 -65 1 -65Q-14 -69 -29 -60Q-26 -64 -22 -66L-25 -66Q-15 -73 3 -68Q-2 -77 -19 -80Q-9 -82 -1 -78L-2 -81Q5 -76 8 -68Q14 -82 27 -82Q14 -75 13 -68Q28 -76 39 -65Q22 -70 14 -65Q33 -66 36 -47Q29 -57 24 -56L22 -60L21 -57Q17 -62 12 -62Q21 -50 15 -39Q16 -49 9 -61Q2 -31 7 0Z"/>
  </defs>
  <path fill="url(#sky)" d="M0 0h360v108H0z"/>
  <circle cx="166" cy="57" r="39" fill="url(#sun)"/>
  <path d="M115 53h93m-92 6h95m-90 7h95m-100 8h95" stroke="var(--surface)" stroke-opacity=".4" stroke-width="2"/>
  <use href="#towers" fill="var(--surface-hover)"/>
  <use href="#towers" fill="url(#windows)"/>
  <path d="M0 77h87v-8h16v9h25v-5h10v9h39v-4h20v-8h18v5h7V58h10v12h15v-5h23v8h12v-4h15v5h63v34H0Z" fill="var(--horizon)"/>
  <path d="M0 85h360v23H0z" fill="url(#sky)"/>
  <path d="M138 87h57m-38 3h48m-83 4h55m6 0h12m-52 7h67m-84 5h29M82 90h26m117 4h12m17 6h19" stroke="var(--accent)" opacity=".62" stroke-width="1.5"/>
  <g fill="var(--horizon)">
    <use href="#palm" transform="translate(317 106) scale(1.16)"/>
    <use href="#palm" transform="translate(304 104) scale(-.76 .76) rotate(-12)"/>
    <path d="M210 108Q253 104 287 98T360 89v19Z"/>
  </g>
</svg>`
