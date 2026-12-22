// Populate the sidebar
//
// This is a script, and not included directly in the page, to control the total size of the book.
// The TOC contains an entry for each page, so if each page includes a copy of the TOC,
// the total size of the page becomes O(n**2).
class MDBookSidebarScrollbox extends HTMLElement {
    constructor() {
        super();
    }
    connectedCallback() {
        this.innerHTML = '<ol class="chapter"><li class="chapter-item expanded affix "><a href="introduction.html">Introduction</a></li><li class="chapter-item expanded affix "><a href="docs.html">About this Documentation</a></li><li class="chapter-item expanded affix "><li class="part-title">Repo Overview</li><li class="chapter-item expanded "><a href="workflows.html"><strong aria-hidden="true">1.</strong> Workflows and Conventions</a></li><li class="chapter-item expanded "><a href="git-conventions.html"><strong aria-hidden="true">2.</strong> Git Conventions</a></li><li class="chapter-item expanded "><a href="repo_structure.html"><strong aria-hidden="true">3.</strong> Project Structure and Code Organization</a></li><li class="chapter-item expanded "><a href="bazel.html"><strong aria-hidden="true">4.</strong> Building with Bazel</a></li><li class="chapter-item expanded "><a href="decisions.html"><strong aria-hidden="true">5.</strong> Decision Records</a></li><li class="chapter-item expanded "><a href="deployment.html"><strong aria-hidden="true">6.</strong> Release, Deployment and Versioning</a></li><li class="chapter-item expanded "><a href="security.html"><strong aria-hidden="true">7.</strong> Security</a></li><li class="chapter-item expanded affix "><li class="spacer"></li><li class="chapter-item expanded affix "><li class="part-title">Modules</li><li class="chapter-item expanded "><a href="dpe/architecture.html"><strong aria-hidden="true">8.</strong> Architecture</a></li><li class="chapter-item expanded "><a href="dpe/metadata-model.html"><strong aria-hidden="true">9.</strong> Metadata Model (v2)</a></li><li class="chapter-item expanded "><a href="dpe/project_structure.html"><strong aria-hidden="true">10.</strong> Project Structure</a></li><li class="chapter-item expanded "><a href="dpe/testing-strategy.html"><strong aria-hidden="true">11.</strong> Testing Strategy</a></li><li class="chapter-item expanded "><a href="dpe/observability.html"><strong aria-hidden="true">12.</strong> Observability</a></li><li class="chapter-item expanded "><a href="dpe/operations.html"><strong aria-hidden="true">13.</strong> Operations</a></li><li class="chapter-item expanded "><a href="dpe/json-api.html"><strong aria-hidden="true">14.</strong> JSON API</a></li><li class="chapter-item expanded "><a href="dpe/oai-pmh.html"><strong aria-hidden="true">15.</strong> OAI-PMH Endpoint</a></li><li class="chapter-item expanded "><a href="dpe/machine-readable-metadata.html"><strong aria-hidden="true">16.</strong> Machine-Readable Metadata</a></li><li class="chapter-item expanded "><a href="dpe/fair-principles.html"><strong aria-hidden="true">17.</strong> FAIR Principles</a></li><li class="chapter-item expanded "><a href="cpe/architecture.html"><strong aria-hidden="true">18.</strong> Architecture</a></li><li class="chapter-item expanded "><a href="cpe/config-language.html"><strong aria-hidden="true">19.</strong> Config Language</a></li><li class="chapter-item expanded "><a href="cpe/component-library.html"><strong aria-hidden="true">20.</strong> Component Library</a></li><li class="chapter-item expanded "><a href="cpe/operations.html"><strong aria-hidden="true">21.</strong> Operations</a></li><li class="chapter-item expanded "><a href="datei/architecture.html"><strong aria-hidden="true">22.</strong> Architecture</a></li><li class="chapter-item expanded "><a href="datei/file-port.html"><strong aria-hidden="true">23.</strong> The File Port</a></li><li class="chapter-item expanded "><a href="datei/corpus-shape.html"><strong aria-hidden="true">24.</strong> Corpus Shape</a></li><li class="chapter-item expanded "><a href="datei/whitespace.html"><strong aria-hidden="true">25.</strong> Whitespace</a></li><li class="chapter-item expanded "><a href="datei/tei.html"><strong aria-hidden="true">26.</strong> The TEI DaTEI Relies On</a></li><li class="chapter-item expanded "><a href="datei/realisation.html"><strong aria-hidden="true">27.</strong> Textual Realisation</a></li><li class="chapter-item expanded "><a href="datei/display-units.html"><strong aria-hidden="true">28.</strong> Display Units</a></li><li class="chapter-item expanded "><a href="datei/chunks-two-layer.html"><strong aria-hidden="true">29.</strong> Chunk Order and Labels</a></li><li class="chapter-item expanded "><a href="datei/milestones.html"><strong aria-hidden="true">30.</strong> Milestones</a></li><li class="chapter-item expanded "><a href="datei/viewer.html"><strong aria-hidden="true">31.</strong> The Viewer</a></li><li class="chapter-item expanded "><a href="datei/toc.html"><strong aria-hidden="true">32.</strong> Tables of Contents</a></li><li class="chapter-item expanded "><a href="datei/images.html"><strong aria-hidden="true">33.</strong> Images</a></li><li class="chapter-item expanded "><a href="datei/registers.html"><strong aria-hidden="true">34.</strong> Registers</a></li><li class="chapter-item expanded "><a href="datei/fields.html"><strong aria-hidden="true">35.</strong> Fields</a></li><li class="chapter-item expanded "><a href="datei/finder.html"><strong aria-hidden="true">36.</strong> The Finder</a></li><li class="chapter-item expanded "><a href="datei/search-index.html"><strong aria-hidden="true">37.</strong> Search</a></li><li class="chapter-item expanded "><a href="datei/judging-a-report.html"><strong aria-hidden="true">38.</strong> Judging a Report</a></li><li class="chapter-item expanded "><a href="datei/reproduction.html"><strong aria-hidden="true">39.</strong> Reproduction</a></li><li class="chapter-item expanded "><a href="datei/operations.html"><strong aria-hidden="true">40.</strong> Operations</a></li><li class="chapter-item expanded "><a href="editor/architecture.html"><strong aria-hidden="true">41.</strong> Architecture</a></li><li class="chapter-item expanded "><a href="editor/routing.html"><strong aria-hidden="true">42.</strong> Routing and Request Handling</a></li><li class="chapter-item expanded "><a href="editor/rendering.html"><strong aria-hidden="true">43.</strong> Rendering, Datastar and Styling</a></li><li class="chapter-item expanded "><a href="editor/persistence.html"><strong aria-hidden="true">44.</strong> Persistence</a></li><li class="chapter-item expanded "><a href="editor/project-representation.html"><strong aria-hidden="true">45.</strong> The Project Representation</a></li><li class="chapter-item expanded "><a href="editor/project-form.html"><strong aria-hidden="true">46.</strong> The Project Form</a></li><li class="chapter-item expanded "><a href="editor/entity-proposals.html"><strong aria-hidden="true">47.</strong> Entity Proposals</a></li><li class="chapter-item expanded "><a href="editor/review.html"><strong aria-hidden="true">48.</strong> The Review Surface</a></li><li class="chapter-item expanded "><a href="editor/status.html"><strong aria-hidden="true">49.</strong> Project State and Online Detection</a></li><li class="chapter-item expanded "><a href="editor/authentication.html"><strong aria-hidden="true">50.</strong> Authentication</a></li><li class="chapter-item expanded "><a href="editor/publishing-to-git.html"><strong aria-hidden="true">51.</strong> Publishing to Git</a></li><li class="chapter-item expanded "><a href="editor/observability.html"><strong aria-hidden="true">52.</strong> Observability</a></li><li class="chapter-item expanded "><a href="editor/operations.html"><strong aria-hidden="true">53.</strong> Operations</a></li><li class="chapter-item expanded "><a href="editor/google-oauth-client.html"><strong aria-hidden="true">54.</strong> Google OAuth Client</a></li><li class="chapter-item expanded "><a href="vre-bridge/operations.html"><strong aria-hidden="true">55.</strong> Operations</a></li><li class="chapter-item expanded "><a href="mosaic/component-api-conventions.html"><strong aria-hidden="true">56.</strong> Component API Conventions</a></li><li class="chapter-item expanded "><a href="dsp-cli/overview.html"><strong aria-hidden="true">57.</strong> Overview</a></li><li class="chapter-item expanded "><a href="dsp-cli/architecture.html"><strong aria-hidden="true">58.</strong> Architecture</a></li><li class="chapter-item expanded "><a href="dsp-cli/testing-strategy.html"><strong aria-hidden="true">59.</strong> Testing Strategy</a></li><li class="chapter-item expanded "><a href="dsp-cli/usage.html"><strong aria-hidden="true">60.</strong> Usage</a></li><li class="chapter-item expanded "><a href="dsp-cli/value-rendering.html"><strong aria-hidden="true">61.</strong> Value Rendering</a></li><li class="chapter-item expanded affix "><li class="spacer"></li><li class="chapter-item expanded affix "><li class="part-title">Fundamentals</li><li class="chapter-item expanded "><a href="fundamentals/processes.html"><strong aria-hidden="true">62.</strong> Discovery, Design and Development Process</a></li><li class="chapter-item expanded "><a href="fundamentals/tech_stack.html"><strong aria-hidden="true">63.</strong> Tech Stack</a></li><li class="chapter-item expanded "><a href="fundamentals/testing.html"><strong aria-hidden="true">64.</strong> Testing and Quality Assurance</a></li><li class="chapter-item expanded "><a href="fundamentals/review-guidelines.html"><strong aria-hidden="true">65.</strong> Review Guidelines</a></li><li class="chapter-item expanded "><a href="fundamentals/onboarding.html"><strong aria-hidden="true">66.</strong> Onboarding</a></li></ol>';
        // Set the current, active page, and reveal it if it's hidden
        let current_page = document.location.href.toString().split("#")[0].split("?")[0];
        if (current_page.endsWith("/")) {
            current_page += "index.html";
        }
        var links = Array.prototype.slice.call(this.querySelectorAll("a"));
        var l = links.length;
        for (var i = 0; i < l; ++i) {
            var link = links[i];
            var href = link.getAttribute("href");
            if (href && !href.startsWith("#") && !/^(?:[a-z+]+:)?\/\//.test(href)) {
                link.href = path_to_root + href;
            }
            // The "index" page is supposed to alias the first chapter in the book.
            if (link.href === current_page || (i === 0 && path_to_root === "" && current_page.endsWith("/index.html"))) {
                link.classList.add("active");
                var parent = link.parentElement;
                if (parent && parent.classList.contains("chapter-item")) {
                    parent.classList.add("expanded");
                }
                while (parent) {
                    if (parent.tagName === "LI" && parent.previousElementSibling) {
                        if (parent.previousElementSibling.classList.contains("chapter-item")) {
                            parent.previousElementSibling.classList.add("expanded");
                        }
                    }
                    parent = parent.parentElement;
                }
            }
        }
        // Track and set sidebar scroll position
        this.addEventListener('click', function(e) {
            if (e.target.tagName === 'A') {
                sessionStorage.setItem('sidebar-scroll', this.scrollTop);
            }
        }, { passive: true });
        var sidebarScrollTop = sessionStorage.getItem('sidebar-scroll');
        sessionStorage.removeItem('sidebar-scroll');
        if (sidebarScrollTop) {
            // preserve sidebar scroll position when navigating via links within sidebar
            this.scrollTop = sidebarScrollTop;
        } else {
            // scroll sidebar to current active section when navigating via "next/previous chapter" buttons
            var activeSection = document.querySelector('#sidebar .active');
            if (activeSection) {
                activeSection.scrollIntoView({ block: 'center' });
            }
        }
        // Toggle buttons
        var sidebarAnchorToggles = document.querySelectorAll('#sidebar a.toggle');
        function toggleSection(ev) {
            ev.currentTarget.parentElement.classList.toggle('expanded');
        }
        Array.from(sidebarAnchorToggles).forEach(function (el) {
            el.addEventListener('click', toggleSection);
        });
    }
}
window.customElements.define("mdbook-sidebar-scrollbox", MDBookSidebarScrollbox);
