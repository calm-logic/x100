// How often each book was lent, and who has what.
(() => {
  const heading = document.createElement("h2");
  heading.textContent = "On loan";
  const list = document.createElement("ul");
  list.id = "on-loan";
  document.getElementById("extra").append(heading, list);
  shelf.parts.push((book, li) => {
    const span = document.createElement("span");
    span.className = "loans";
    span.textContent = "Lent " + book.loans + (book.loans === 1 ? " time" : " times");
    li.appendChild(span);
  });
  shelf.after.push(async () => {
    const answer = await fetch("/api/loans");
    const loans = answer.ok ? await answer.json() : [];
    list.innerHTML = "";
    for (const loan of loans) {
      const li = document.createElement("li");
      li.textContent = loan.name + ": " + loan.title;
      list.appendChild(li);
    }
  });
})();
