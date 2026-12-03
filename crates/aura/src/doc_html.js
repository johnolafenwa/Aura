const input = document.querySelector("#search");
const empty = document.querySelector("#search-empty");
const entries = Array.from(document.querySelectorAll("[data-search-entry]"), (element) => ({
    element,
    text: element.textContent.toLowerCase(),
}));

function updateSearch() {
    const terms = input.value.toLowerCase().trim().split(/\s+/);
    let found = false;
    for (const { element, text } of entries) {
        element.hidden = !terms.every((term) => text.includes(term));
        found ||= !element.hidden;
    }
    empty.hidden = found;
}

input.addEventListener("input", updateSearch);
updateSearch();
