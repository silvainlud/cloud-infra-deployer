package eu.silvain.deployer.keycloak;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.regex.Pattern;

/**
 * Construit la valeur du claim {@code deployer_acces} (contrat versionné v1, voir docs/rust/DROITS-PERIMETRES.md §6.5).
 *
 * <p>Classe volontairement sans dépendance à Keycloak : elle reçoit des données simples (groupe, attributs, rôles) et
 * applique les mêmes règles de validité que le deployer, afin d'être testée sans instance. Chaque groupe est traité
 * séparément : jamais de produit croisé entre le périmètre d'un groupe et les rôles d'un autre.
 *
 * <p>Règles (le deployer les revérifie à la réception ; un groupe invalide est écarté en entier) :
 * <ul>
 *   <li>groupe de droits périmétrés : attribut {@code perimetre} présent avec exactement une valeur valide ;</li>
 *   <li>groupe de droits globaux : attribut {@code deployer_global} = {@code true} et aucun attribut {@code perimetre} ;</li>
 *   <li>groupe universel (couvre tous les périmètres, peut porter droits périmétrés et globaux) : attribut
 *       {@code deployer_universel} = {@code true} (exactement une valeur) et ni {@code perimetre} ni {@code deployer_global} ;
 *       l'entrée porte {@code perimetre = "tous"} et {@code universel = true}. Jamais déduit d'un attribut absent ;</li>
 *   <li>tout autre groupe (sans ces attributs) n'est pas un groupe de droits du deployer : ignoré, sans erreur ;</li>
 *   <li>seuls les rôles du <em>client du deployer</em>, affectés <em>directement</em> au groupe, sont transmis : pas de
 *       rôles composites ni de rôles hérités du groupe parent, afin de ne créer aucun droit implicite.</li>
 * </ul>
 */
public final class AccessClaimBuilder {

    public static final String CLAIM = "deployer_acces";
    public static final int VERSION = 1;
    public static final String ATTR_SCOPE = "perimetre";
    public static final String ATTR_GLOBAL = "deployer_global";
    public static final String ATTR_UNIVERSAL = "deployer_universel";
    public static final int MAX_GROUPS = 64;
    public static final int MAX_ROLES_PER_GROUP = 64;

    /** Même grammaire que le deployer : {@code [A-Za-z0-9][A-Za-z0-9._-]{0,62}}, ni {@code tous} (casse comprise) ici. */
    private static final Pattern STACK = Pattern.compile("[A-Za-z0-9][A-Za-z0-9._-]{0,62}");
    private static final String ALL = "tous";

    /** Données d'un groupe de l'utilisateur, déjà extraites de Keycloak. */
    public record GroupData(String id, String name, Map<String, List<String>> attributes, List<String> clientRoles) {}

    private AccessClaimBuilder() {}

    /** Valeur du périmètre d'un groupe, ou {@code null} si invalide (absent, multiple, vide, forme non reconnue). */
    static String scopeOf(Map<String, List<String>> attributes) {
        List<String> v = attributes == null ? null : attributes.get(ATTR_SCOPE);
        if (v == null || v.size() != 1) {
            return null;
        }
        String s = v.get(0);
        if (s == null) {
            return null;
        }
        if (s.equals(ALL)) {
            return ALL;
        }
        return !s.equalsIgnoreCase(ALL) && STACK.matcher(s).matches() ? s : null;
    }

    private static boolean isGlobal(Map<String, List<String>> attributes) {
        List<String> v = attributes == null ? null : attributes.get(ATTR_GLOBAL);
        return v != null && v.size() == 1 && "true".equals(v.get(0)) && !attributes.containsKey(ATTR_SCOPE);
    }

    private static boolean isUniversal(Map<String, List<String>> attributes) {
        List<String> v = attributes == null ? null : attributes.get(ATTR_UNIVERSAL);
        return v != null && v.size() == 1 && "true".equals(v.get(0))
            && !attributes.containsKey(ATTR_SCOPE) && !attributes.containsKey(ATTR_GLOBAL);
    }

    /** Une entrée par groupe de droits reconnu, dans l'ordre d'identifiant (déterministe). Jamais {@code null}. */
    public static Map<String, Object> build(List<GroupData> groups) {
        final List<Map<String, Object>> out = new ArrayList<>();
        groups.stream()
            .sorted((a, b) -> a.id().compareTo(b.id()))
            .forEach(g -> {
                boolean declaredUniversal = g.attributes() != null && g.attributes().containsKey(ATTR_UNIVERSAL);
                if (declaredUniversal) {
                    if (!isUniversal(g.attributes())) {
                        return; // marquage universel invalide ou mêlé à un autre attribut de périmètre : aucun droit
                    }
                    List<String> uroles = g.clientRoles().stream().distinct().sorted().toList();
                    if (uroles.size() > MAX_ROLES_PER_GROUP) {
                        return;
                    }
                    Map<String, Object> entry = new LinkedHashMap<>();
                    entry.put("id", g.id());
                    entry.put("groupe", g.name());
                    entry.put("perimetre", ALL);
                    entry.put("universel", true);
                    entry.put("roles", uroles);
                    out.add(entry);
                    return;
                }
                boolean global = isGlobal(g.attributes());
                boolean scoped = g.attributes() != null && g.attributes().containsKey(ATTR_SCOPE);
                boolean declaredGlobal = g.attributes() != null && g.attributes().containsKey(ATTR_GLOBAL);
                if (declaredGlobal && scoped) {
                    return; // à la fois global et périmétré : ambigu, aucun droit
                }
                if (!global && !scoped) {
                    return; // pas un groupe de droits du deployer
                }
                Object perimetre;
                if (global) {
                    perimetre = null;
                } else {
                    String s = scopeOf(g.attributes());
                    if (s == null) {
                        return; // périmètre absent, multiple ou invalide : aucun droit pour ce groupe
                    }
                    perimetre = s;
                }
                List<String> roles = g.clientRoles().stream().distinct().sorted().toList();
                if (roles.size() > MAX_ROLES_PER_GROUP) {
                    return;
                }
                Map<String, Object> entry = new LinkedHashMap<>();
                entry.put("id", g.id());
                entry.put("groupe", g.name());
                entry.put("perimetre", perimetre); // null explicite = groupe global
                entry.put("roles", roles);
                out.add(entry);
            });
        if (out.size() > MAX_GROUPS) {
            // Jeton trop volumineux : aucun droit plutôt qu'une liste tronquée (qui accorderait un sous-ensemble arbitraire).
            out.clear();
        }
        Map<String, Object> claim = new LinkedHashMap<>();
        claim.put("version", VERSION);
        claim.put("groupes", out);
        return claim;
    }
}
